// The accounts fixture, whose tests hold password hashing and token refreshes at
// a known point, so a second request can arrive before the first one resumes:
// reddont waits while the data directory has a "password.pause" or
// "refresh.pause" file (src/test_hooks.rs).
require("./accounts-server.cjs");
