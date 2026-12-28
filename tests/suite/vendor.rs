//! The copy of dash.js that plays videos.
use crate::support::assert_has;
use serde_json::Value;

#[test]
fn the_copy_is_the_release_the_repository_names() {
    // An update to dev/vendor/package.json fails here until dev/vendor/dash.sh
    // has put the release's files in src/vendor.
    let names: Value = serde_json::from_str(include_str!("../../dev/vendor/package.json")).unwrap();
    let version = &names["dependencies"]["dashjs"];
    assert_has(include_str!("../../src/vendor/dash.all.min.js"), &format!("={version};"));
}
