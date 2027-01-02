//! The processor time and the memory that the running containers use.

use serde_json::{Map, Value, json};

use super::api::{Answered, name};
use super::server::Reply;
use super::upstream::Upstream;

/// One sample of each running container. The page computes percentages from
/// two of them, so no request has to wait for the second one.
pub fn samples(upstream: &Upstream) -> Answered {
    let (status, body) = upstream.ask("GET", "/containers/json", &Value::Null)?;
    let containers: Value = serde_json::from_slice(&body).unwrap_or_default();
    let Some(containers) = containers.as_array().filter(|_| status == 200) else {
        return Err(Reply::error(
            502,
            "The Engine API didn't list its containers",
        ));
    };
    let mut samples = Map::new();
    for container in containers {
        let Ok(id) = name(container["Id"].as_str()) else {
            continue;
        };
        let path = format!("/containers/{id}/stats?stream=0&one-shot=1");
        // One may have ended since, and an older engine has no samples.
        let Ok((200, body)) = upstream.ask("GET", &path, &Value::Null) else {
            continue;
        };
        if let Some(sample) = serde_json::from_slice(&body).ok().as_ref().and_then(sample) {
            samples.insert(id.to_owned(), sample);
        }
    }
    Ok(Reply::json(200, &Value::Object(samples)))
}

/// What the page needs of Docker's document, or `None` for a container that
/// doesn't run.
fn sample(document: &Value) -> Option<Value> {
    let (cpu, memory) = (&document["cpu_stats"], &document["memory_stats"]);
    let used = memory["usage"].as_u64()?;
    // As `docker stats` does: without the files that Linux can drop, which
    // cgroup v1 and v2 call differently.
    let parts = &memory["stats"];
    let files = parts["total_inactive_file"]
        .as_u64()
        .or(parts["inactive_file"].as_u64())
        .filter(|files| *files < used);
    Some(json!({
        "cpu": cpu["cpu_usage"]["total_usage"].as_u64()?,
        "system": cpu["system_cpu_usage"].as_u64()?,
        "cpus": cpu["online_cpus"].as_u64()?,
        "memory": used - files.unwrap_or(0),
        "limit": memory["limit"],
    }))
}
