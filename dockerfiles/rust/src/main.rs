fn main() {
    let name = std::env::args().nth(1).unwrap_or_else(|| "Rust".to_owned());
    println!("Hello, {name}, from Rust in Bocker!");
}
