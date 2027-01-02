//! `compose ps`.

use anyhow::Result;

use super::project::Loaded;
use crate::{containers::listing::write_table, store::Store};

pub fn run(store: &Store, loaded: &Loaded) -> Result<()> {
    let mut rows = vec![["NAME", "IMAGE", "STATUS"].map(str::to_owned).to_vec()];
    for record in store.project_containers(&loaded.name)? {
        let state = store.state(&record.key)?;
        let status = state["status"].as_str().unwrap_or("unknown").to_owned();
        rows.push(vec![record.name, record.image, status]);
    }
    write_table(&mut std::io::stdout().lock(), rows.into_iter())?;
    Ok(())
}
