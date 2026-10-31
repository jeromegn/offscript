// The native-cache unit test calls these in independently prepared stores,
// with variable-length run-time property names before the first lazy call.
function lazyPlacementFirst() {
  return ["alignment-first-value", "Request timed out"];
}
function lazyPlacementSecond() {
  return "Request timed out";
}
