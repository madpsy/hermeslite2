fn main() {
    println!("cargo:rerun-if-changed=schema/control.proto");
    let fds = protox::compile(["schema/control.proto"], ["schema"]).expect("control.proto");
    prost_build::Config::new().compile_fds(fds).expect("generate Rust from control.proto");
}
