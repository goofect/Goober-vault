use std::path::PathBuf;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let output = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../src/host/bindings");
    if output.exists() {
        std::fs::remove_dir_all(&output)?;
    }
    notes_app_lib::bindings::export_host_bindings(&output)
}
