// The lazy runtime regression loads these exact bytes twice in one program.
// Reflection may share a source identity; the two captures and lazy ids differ.
var sharedLazySources = typeof sharedLazySources === "undefined" ? [] : sharedLazySources;
(function () {
  var base = sharedLazySources.length;
  sharedLazySources.push(function sharedLazyCapture(value) { return base + value; });
})();
if (sharedLazySources.length === 2) {
  var sharedLazyLeft = sharedLazySources[0], sharedLazyRight = sharedLazySources[1];
  if (sharedLazyLeft === sharedLazyRight) throw new Error("shared closure identity");
  if (sharedLazyLeft.name !== "sharedLazyCapture" || sharedLazyRight.length !== 1) throw new Error("initial reflection");
  if (Function.prototype.toString.call(sharedLazyLeft) !== Function.prototype.toString.call(sharedLazyRight)) throw new Error("source reflection");
  Object.defineProperty(sharedLazyLeft, "name", { value: "left" });
  Object.defineProperty(sharedLazyLeft, "length", { value: 7 });
  sharedLazyLeft.prototype.marker = 42;
  if (sharedLazyRight.call(null, 10) !== 11 || sharedLazyLeft(10) !== 10) throw new Error("distinct unhealed captures");
  if (sharedLazyLeft(20) !== 20 || sharedLazyRight(20) !== 21) throw new Error("distinct healed captures");
  if (sharedLazyLeft.name !== "left" || sharedLazyLeft.length !== 7 || sharedLazyRight.length !== 1) throw new Error("reflection after healing");
  if (new sharedLazyLeft(10).marker !== 42) throw new Error("constructor prototype");
  print("shared lazy sites ok");
}
