//! The settings of `POST /containers/create` that are neither resources nor
//! part of the first options, as arguments of `bocker create`. So both check
//! them in the same way. An empty value means that the client has none.

use std::collections::BTreeSet;

use anyhow::Result;
use serde_json::Value;

use super::write::{as_bad, bad, strings};
use crate::{
    networks::{Joining, is_predefined, parse_ip},
    store::Store,
};

/// The networks of a request: the one of `NetworkMode`, and all others in
/// `EndpointsConfig`.
pub(super) struct Networks<'a> {
    pub(super) mode: &'a str,
    /// How the container joins the network of the mode.
    pub(super) endpoint: Option<&'a Value>,
    pub(super) others: Vec<(String, Joining)>,
}

impl<'a> Networks<'a> {
    pub(super) fn read(store: &Store, body: &'a Value) -> Result<Self> {
        let given = body["HostConfig"]["NetworkMode"]
            .as_str()
            .unwrap_or_default();
        let mode = match given {
            "" | "default" => "none",
            other => other,
        };
        // Either of them can be the ID of a network.
        let name = |reference: &str| store.find_network(reference).ok().map(|found| found.name);
        let own = name(mode).filter(|name| !is_predefined(name));
        let mut networks = Self {
            mode,
            endpoint: None,
            others: Vec::new(),
        };
        let endpoints = body["NetworkingConfig"]["EndpointsConfig"].as_object();
        for (reference, endpoint) in endpoints.into_iter().flatten() {
            let is_own =
                reference == given || reference == mode || own.is_some() && name(reference) == own;
            if is_own && networks.endpoint.is_none() {
                networks.endpoint = Some(endpoint);
            } else {
                networks
                    .others
                    .push((reference.clone(), joining(endpoint)?));
            }
        }
        Ok(networks)
    }
}

/// How a container joins a network, from Docker's `EndpointSettings`.
pub(super) fn joining(endpoint: &Value) -> Result<Joining> {
    Ok(Joining {
        aliases: strings(&endpoint["Aliases"]),
        ip: given(&endpoint["IPAMConfig"]["IPv4Address"])
            .map(parse_ip)
            .transpose()
            .map_err(as_bad)?,
        gw_priority: endpoint["GwPriority"].as_i64().unwrap_or_default(),
        mac: given(&endpoint["MacAddress"])
            .map(str::parse)
            .transpose()
            .map_err(as_bad)?,
    })
}

fn given(value: &Value) -> Option<&str> {
    value.as_str().filter(|text| !text.is_empty())
}

/// `KEY=VALUE` for each entry of an object.
fn pairs(value: &Value) -> impl Iterator<Item = String> {
    value
        .as_object()
        .into_iter()
        .flatten()
        .map(|(key, value)| format!("{key}={}", value.as_str().unwrap_or_default()))
}

pub(super) fn args(body: &Value, endpoint: Option<&Value>) -> Result<Vec<String>> {
    let host = &body["HostConfig"];
    let mut args = Vec::new();
    let mut push = |flag: &str, value: &str| args.push(format!("--{flag}={value}"));
    for (flag, value) in [
        ("hostname", &body["Hostname"]),
        ("domainname", &body["Domainname"]),
        ("ipc", &host["IpcMode"]),
        ("pid", &host["PidMode"]),
        ("uts", &host["UTSMode"]),
        ("cgroupns", &host["CgroupnsMode"]),
        ("userns", &host["UsernsMode"]),
        ("cgroup-parent", &host["CgroupParent"]),
        ("volume-driver", &host["VolumeDriver"]),
        ("log-driver", &host["LogConfig"]["Type"]),
    ] {
        if let Some(value) = given(value) {
            push(flag, value);
        }
    }
    for (stream, field) in [
        ("stdin", "AttachStdin"),
        ("stdout", "AttachStdout"),
        ("stderr", "AttachStderr"),
    ] {
        if body[field].as_bool() == Some(true) {
            push("attach", stream);
        }
    }
    for (flag, values) in [
        ("annotation", &host["Annotations"]),
        ("sysctl", &host["Sysctls"]),
        ("log-opt", &host["LogConfig"]["Config"]),
    ] {
        for pair in pairs(values) {
            push(flag, &pair);
        }
    }
    if let Some(score) = host["OomScoreAdj"].as_i64().filter(|score| *score != 0) {
        push("oom-score-adj", &score.to_string());
    }
    for container in strings(&host["VolumesFrom"]) {
        push("volumes-from", &container);
    }
    for device in host["Devices"].as_array().into_iter().flatten() {
        let path = given(&device["PathOnHost"]).unwrap_or_default();
        let inside = given(&device["PathInContainer"]).unwrap_or(path);
        let allowed = given(&device["CgroupPermissions"]).unwrap_or("rwm");
        push("device", &format!("{path}:{inside}:{allowed}"));
    }
    for target in volumes(body) {
        push("volume", target);
    }
    if let Some(mac) = mac_address(body, endpoint)? {
        push("mac-address", mac);
    }
    Ok(args)
}

/// The targets of volumes without a name, as `-v TARGET` gives them. Another
/// mount at the same place wins, as in Docker.
fn volumes(body: &Value) -> impl Iterator<Item = &String> {
    let host = &body["HostConfig"];
    let binds = host["Binds"].as_array().into_iter().flatten();
    let binds = binds.filter_map(|bind| bind.as_str()?.split(':').nth(1));
    let mounts = host["Mounts"].as_array().into_iter().flatten();
    let mounts = mounts.filter_map(|mount| mount["Target"].as_str());
    let tmpfs = host["Tmpfs"].as_object().into_iter().flatten();
    let tmpfs = tmpfs.map(|(target, _)| target.as_str());
    let end = |target: &str| target.trim_end_matches('/').to_owned();
    let taken: BTreeSet<String> = binds.chain(mounts).chain(tmpfs).map(end).collect();
    let volumes = body["Volumes"].as_object().into_iter().flatten();
    volumes
        .map(|(target, _)| target)
        .filter(move |target| !taken.contains(&end(target)))
}

/// Clients before API 1.44 give the address for the container, and others
/// for its network.
fn mac_address<'a>(body: &'a Value, endpoint: Option<&'a Value>) -> Result<Option<&'a str>> {
    let container = given(&body["MacAddress"]);
    let network = endpoint.and_then(|endpoint| given(&endpoint["MacAddress"]));
    if let (Some(container), Some(network)) = (container, network)
        && !container.eq_ignore_ascii_case(network)
    {
        return Err(bad(
            "the container-wide MAC address must match the endpoint-specific MAC address \
             for the main network, or be left empty",
        ));
    }
    Ok(network.or(container))
}
