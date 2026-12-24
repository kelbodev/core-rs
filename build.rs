// Il target di compilazione (es. x86_64-unknown-linux-gnu): l'aggiornamento di Kelbo sceglie
// l'archivio della release fatto per questo stesso target.
fn main() {
    println!(
        "cargo:rustc-env=KELBO_TARGET={}",
        std::env::var("TARGET").unwrap_or_default()
    );
    println!("cargo:rerun-if-changed=build.rs");
}
