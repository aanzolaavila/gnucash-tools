//! Genera el código gRPC desde el contrato compartido en proto/.
use std::{env, path::PathBuf};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let proto_root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../proto");
    let proto = proto_root.join("gnucash/v1/gnucash.proto");
    println!("cargo:rerun-if-changed={}", proto.display());
    let descriptor = PathBuf::from(env::var("OUT_DIR")?).join("gnucash_descriptor.bin");
    tonic_prost_build::configure()
        .build_client(false)
        .file_descriptor_set_path(descriptor)
        .compile_protos(&[proto], &[proto_root])?;
    Ok(())
}
