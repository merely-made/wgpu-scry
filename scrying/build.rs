fn main() {
    let wpe = std::env::var_os("CARGO_FEATURE_WPE").is_some();
    let linux = std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("linux");
    if wpe && linux {
        pkg_config::Config::new()
            .atleast_version("2.54")
            .probe("wpe-webkit-2.0")
            .expect(
                "wpe feature requires WPEWebKit ≥ 2.54 dev libs \
                 (dnf install wpewebkit-devel); pkg-config wpe-webkit-2.0 failed",
            );
    }
}
