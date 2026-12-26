// What a process the tests start takes from this one's environment, on top of
// the settings a test gives it: where programs are, where reddont was built,
// and where a coverage run (dev/test-coverage) collects its counts.
const NAMES = ["PATH", "REDDONT_TEST_TARGET", "LLVM_PROFILE_FILE"];

module.exports = Object.fromEntries(NAMES.filter((name) => process.env[name]).map((name) => [name, process.env[name]]));
