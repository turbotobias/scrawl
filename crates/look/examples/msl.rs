//! Prints the look's shading as Metal: `cargo run -p look --features msl --example msl`

fn main() {
    match look::shade::msl() {
        Ok(text) => print!("{text}"),
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(1);
        }
    }
}
