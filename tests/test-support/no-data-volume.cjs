// Preloaded before db.js in the data directory test. Hides a /data volume on
// the test machine, so the test can never open a real installation's database.
process.env.REDDONT_TEST_DATA_VOLUME = "/nonexistent-data-volume";
