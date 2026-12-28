use crate::support::{TempDir, assert_matches};
use reddont::utils::assets::{Assets, KEPT};
use std::fs::{File, FileTimes};
use std::time::UNIX_EPOCH;

fn site() -> (TempDir, Assets) {
    let dir = TempDir::new("assets");
    dir.write("site.css", "body {}");
    dir.write("vendor-files/player.js", "play()");
    let roots = vec![("/vendor/".into(), dir.path().join("vendor-files")), ("/".into(), dir.path().into())];
    (dir, Assets::new(roots))
}

#[test]
fn addresses_carry_a_version_that_changes_with_the_files_contents_only() {
    let (dir, assets) = site();
    let first = assets.asset_url("/site.css");
    assert_matches(&first, r"^/site\.css\?v=[0-9a-f]{12}$");
    assert_eq!(assets.asset_url("/site.css"), first);
    assert_matches(&assets.asset_url("/vendor/player.js"), r"^/vendor/player\.js\?v=[0-9a-f]{12}$");

    let file = dir.write("site.css", "body { color: red }");
    let second = assets.asset_url("/site.css");
    assert_ne!(second, first);

    // A new copy of the same file, as in a rebuilt image, keeps its address.
    let times = FileTimes::new().set_accessed(UNIX_EPOCH).set_modified(UNIX_EPOCH);
    File::options().write(true).open(file).unwrap().set_times(times).unwrap();
    assert_eq!(assets.asset_url("/site.css"), second);
}

#[test]
fn addresses_stay_as_they_are_for_a_file_that_isnt_there() {
    let (_dir, assets) = site();
    assert_eq!(assets.asset_url("/no-such-theme.css"), "/no-such-theme.css");
}

#[test]
fn browsers_keep_only_the_current_version() {
    let (dir, assets) = site();
    let file = dir.path().join("site.css");
    let url = assets.asset_url("/site.css");
    assert!(assets.is_current(&file, url.split_once("?v=").map(|(_, version)| version)));
    assert_eq!(KEPT, "public, max-age=31536000, immutable");
    for version in [None, Some("0123456789ab")] {
        assert!(!assets.is_current(&file, version));
    }
}
