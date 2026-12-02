#[test]
fn installer_success_requires_observed_endpoints() {
    use remote_bridge_hub_lib::audio::vb_cable::installer_observed_ready;
    assert!(!installer_observed_ready(Some(0), false, false));
    assert!(!installer_observed_ready(Some(3010), true, false));
    assert!(installer_observed_ready(Some(1), true, true));
}
