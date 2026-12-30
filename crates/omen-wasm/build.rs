//! Gives the WebAssembly module a stack as deep as a native main thread's. The
//! linker's default is 1 MiB, which recursive front-end passes can exhaust.

fn main() {
    println!("cargo::rerun-if-changed=build.rs");
    if std::env::var("CARGO_CFG_TARGET_ARCH").as_deref() == Ok("wasm32") {
        println!("cargo::rustc-link-arg-cdylib=-zstack-size={}", 8 << 20);
    }
}
