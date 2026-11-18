// The CLI load-count check runs each of these callbacks in a fresh process.
const probes = [
  () => new Intl.NumberFormat("en-US").format(1234.5),
  () => new Intl.Locale("en-US").getWeekInfo().firstDay,
  () => Intl.supportedValuesOf("currency")[0],
  () => new Intl.DisplayNames("en", {type: "language"}).of("fr-CA"),
  () => new Intl.Segmenter("en").segment("Café").containing(1).segment,
  () => new Intl.DurationFormat("en", {style: "digital"}).format({hours: 1, seconds: 2}),
  () => new Intl.DateTimeFormat("en", {timeZone: "UTC"}).format(0),
  () => new Intl.PluralRules("en").select(2),
  () => new Intl.Collator("en").compare("a", "b"),
  () => new Intl.ListFormat("en").format(["a", "b", "c"]),
  () => new Intl.RelativeTimeFormat("en").format(2, "day"),
];

for (const probe of probes) print(JSON.stringify(probe()));


// Deferred dispatch exercises a constructor whose name was computed.
const number = new Intl.NumberFormat("en");
const first = number.format(1234);
const compare = new Intl["Col" + "lator"]("en");
print(JSON.stringify([first, compare.compare("a", "b"), compare.compare("b", "a"), number.format(12)]));
