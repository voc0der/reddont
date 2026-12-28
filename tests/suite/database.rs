//! Where the database lives, and opening one from an earlier release.
use crate::support::{TempDir, set_env};
use reddont::db::Db;
use rusqlite::Connection;
use std::path::Path;

/// The folders the database can go in, by the setting that names each.
struct Folders(TempDir);

impl Folders {
    fn path(&self, name: &str) -> String {
        self.0.path().join(name).to_str().unwrap().into()
    }

    /// Opens a database with only these settings, and says where it went.
    fn open(&self, settings: &[&str]) -> String {
        let folders: Vec<(&str, String)> = settings.iter().map(|name| (*name, self.path(name))).collect();
        set_env(&folders.iter().map(|(name, folder)| (*name, folder.as_str())).collect::<Vec<_>>());
        let data_dir = Db::open().unwrap().data_dir;
        assert!(data_dir.join("reddont.db").exists());
        data_dir.strip_prefix(self.0.path()).unwrap().to_str().unwrap().into()
    }
}

#[test]
fn outside_a_container_the_data_folder_setting_goes_first_then_xdgs_then_home() {
    // Without a stand-in for it, a container's own /data would count.
    let absent = "REDDONT_TEST_DATA_VOLUME";
    let folders = Folders(TempDir::new("data-dir"));
    assert_eq!(folders.open(&[absent, "HOME", "XDG_DATA_HOME", "REDDONT_DATA_DIR"]), "REDDONT_DATA_DIR");
    assert_eq!(folders.open(&[absent, "HOME", "XDG_DATA_HOME"]), "XDG_DATA_HOME/reddont");
    assert_eq!(folders.open(&[absent, "HOME"]), "HOME/.local/share/reddont");
}

#[test]
fn a_containers_data_volume_is_used_unless_the_setting_names_another() {
    let volume = "REDDONT_TEST_DATA_VOLUME";
    let folders = Folders(TempDir::new("data-dir"));
    std::fs::create_dir(folders.path(volume)).unwrap();
    assert_eq!(folders.open(&[volume, "HOME", "XDG_DATA_HOME", "REDDONT_DATA_DIR"]), "REDDONT_DATA_DIR");
    assert_eq!(folders.open(&[volume, "HOME", "XDG_DATA_HOME"]), volume);
    assert!(!Path::new(&folders.path("XDG_DATA_HOME")).exists());
}

#[test]
fn existing_accounts_are_read_only_after_upgrading() {
    let folder = TempDir::new("upgrade");
    let old = Connection::open(folder.path().join("reddont.db")).unwrap();
    old.execute_batch(
        "CREATE TABLE users (id INTEGER PRIMARY KEY, username TEXT UNIQUE, password_hash TEXT);
         INSERT INTO users (username) VALUES ('existing');",
    )
    .unwrap();
    let db = Db::open_in(folder.path().into()).unwrap();
    assert!(db.user_named("existing").unwrap().unwrap().read_only);
}
