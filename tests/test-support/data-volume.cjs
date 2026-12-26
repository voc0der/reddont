// Preloaded before db.js in the data directory test. Stands the directory in
// TEST_DATA_VOLUME in for a container's /data volume, so the test can never
// open a real installation's database.
const volume = process.env.TEST_DATA_VOLUME;
if (!volume) throw new Error("The data volume test requires TEST_DATA_VOLUME");
process.env.REDDONT_TEST_DATA_VOLUME = volume;
