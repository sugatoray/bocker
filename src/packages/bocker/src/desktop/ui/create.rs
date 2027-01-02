//! New volumes and networks, from the fields of their forms and only those.

use serde_json::{Value, json};

use super::api::{Answered, bad, name, whole};
use super::server::Reply;
use super::upstream::Upstream;

pub fn volume(upstream: &Upstream, form: &Value) -> Answered {
    let name = name(form["name"].as_str().map(str::trim))?;
    // Docker answers with the old volume, as if it were new.
    let (status, _) = upstream.ask("GET", &format!("/volumes/{name}"), &Value::Null)?;
    if status == 200 {
        let message = format!("There is already a volume with the name {name}");
        return Err(Reply::error(409, message));
    }
    send(upstream, "/volumes/create", &json!({ "Name": name }))
}

pub fn network(upstream: &Upstream, form: &Value) -> Answered {
    let address = |field: &str| match &form[field] {
        Value::Null => Ok(None),
        Value::String(text) => Ok(Some(text.trim()).filter(|text| !text.is_empty())),
        _ => Err(bad(format!("{field} must be text"))),
    };
    let (subnet, gateway) = (address("subnet")?, address("gateway")?);
    let mut network = json!({
        "Name": name(form["name"].as_str().map(str::trim))?,
        "Driver": "bridge",
        "Internal": form["internal"] == true,
    });
    match (subnet, gateway) {
        (None, None) => {}
        (None, Some(_)) => return Err(bad("A gateway needs a subnet, such as 10.20.0.0/24")),
        (Some(subnet), gateway) => {
            let mut range = json!({ "Subnet": subnet });
            if let Some(gateway) = gateway {
                range["Gateway"] = gateway.into();
            }
            network["IPAM"] = json!({ "Config": [range] });
        }
    }
    send(upstream, "/networks/create", &network)
}

fn send(upstream: &Upstream, path: &str, body: &Value) -> Answered {
    let (status, answer) = upstream.ask("POST", path, body)?;
    Ok(match status {
        201 => Reply::json(200, &json!({})),
        _ => whole(status, answer),
    })
}
