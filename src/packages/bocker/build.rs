// `cfg(engine)`: this build runs containers itself, which needs Linux and
// the default `engine` feature. Without either (macOS, Windows, or
// `--no-default-features`), only the client parts that reach the Bocker VM
// are built.
fn main() {
    println!("cargo::rustc-check-cfg=cfg(engine)");
    let linux = std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("linux");
    if linux && std::env::var_os("CARGO_FEATURE_ENGINE").is_some() {
        println!("cargo::rustc-cfg=engine");
    }
}
