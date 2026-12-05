fn main() {
    println!("cargo:rustc-link-arg-cdylib=/DELAYLOAD:ctavi-probe-delayed.dll");
    println!("cargo:rustc-link-lib=delayimp");
}
