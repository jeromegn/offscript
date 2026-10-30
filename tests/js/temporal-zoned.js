// Temporal.ZonedDateTime, PlainYearMonth, PlainMonthDay and Now
// (docs/temporal.md). Named zones come from the host's time zone database;
// without one they are RangeErrors and only UTC and offsets are checked.
function check(actual, expected, what) {
  if (actual !== expected) throw new Error(what + ": expected " + expected + ", got " + actual);
}
function throws(type, f, what) {
  try { f(); } catch (e) { if (e instanceof type) return; throw new Error(what + ": wrong error " + e); }
  throw new Error(what + ": no error");
}

var utc = new Temporal.ZonedDateTime(1000000000000000000n, "UTC");
check(utc.toString(), "2001-09-09T01:46:40+00:00[UTC]", "UTC toString");
check(utc.hour + ":" + utc.minute + " " + utc.offset + " " + utc.timeZoneId, "1:46 +00:00 UTC", "UTC fields");
check(new Temporal.ZonedDateTime(0n, "etc/gmt").timeZoneId, "Etc/GMT", "case-normalized alias");
check(new Temporal.ZonedDateTime(0n, "Etc/GMT").equals(new Temporal.ZonedDateTime(0n, "UTC")), true, "UTC aliases are equal");
var offset = Temporal.ZonedDateTime.from("2020-01-01T12:00+05:30[+05:30]");
check(offset.toInstant().toString(), "2020-01-01T06:30:00Z", "offset zone");
check(offset.getTimeZoneTransition("next"), null, "offset zones have no transitions");
check(offset.withTimeZone("UTC").hour, 6, "withTimeZone");
check(utc.round({ smallestUnit: "hour" }).toString(), "2001-09-09T02:00:00+00:00[UTC]", "round");
check(utc.until(utc.add({ days: 1, hours: 2 }), { largestUnit: "day" }).toString(), "P1DT2H", "until");
throws(RangeError, function () { new Temporal.ZonedDateTime(0n, "2020-01-01T00:00Z"); }, "constructor takes identifiers only");
throws(RangeError, function () { Temporal.ZonedDateTime.from("2020-01-01T00:00+01:00[UTC]"); }, "offset mismatch");
check(Temporal.ZonedDateTime.from("2020-01-01T00:00+01:00[UTC]", { offset: "use" }).hour, 23, "offset use");

var named;
try { named = Temporal.ZonedDateTime.from("2020-03-08T02:30[America/New_York]"); }
catch (e) { if (!(e instanceof RangeError)) throw e; }
if (named !== undefined) {
  check(named.toString(), "2020-03-08T03:30:00-04:00[America/New_York]", "gap moves forward");
  check(Temporal.ZonedDateTime.from("2020-03-08T02:30[America/New_York]", { disambiguation: "earlier" }).hour, 1, "earlier in a gap");
  throws(RangeError, function () { Temporal.ZonedDateTime.from("2020-03-08T02:30[America/New_York]", { disambiguation: "reject" }); }, "reject in a gap");
  var fold = Temporal.ZonedDateTime.from("2020-11-01T01:30[America/New_York]", { disambiguation: "later" });
  check(fold.offset, "-05:00", "later in a fold");
  check(named.hoursInDay, 23, "hoursInDay on the transition day");
  var summer = Temporal.ZonedDateTime.from("2020-06-01T12:00[America/New_York]");
  check(summer.getTimeZoneTransition("next").toString(), "2020-11-01T01:00:00-05:00[America/New_York]", "next transition");
  check(summer.getTimeZoneTransition("previous").toString(), "2020-03-08T03:00:00-04:00[America/New_York]", "previous transition");
  check(summer.add({ months: 6 }).toString(), "2020-12-01T12:00:00-05:00[America/New_York]", "add across a transition");
  check(new Temporal.ZonedDateTime(0n, "america/new_york").timeZoneId, "America/New_York", "case-normalized name");
  var far = Temporal.ZonedDateTime.from("+100000-07-01T12:00[America/New_York]");
  check(far.offset, "-04:00", "rules repeat far in the future");
}
throws(RangeError, function () { new Temporal.ZonedDateTime(0n, "America/Nonexistent"); }, "unknown zone");

var yearMonth = Temporal.PlainYearMonth.from("2020-05");
check(yearMonth.add({ months: 9 }).toString(), "2021-02", "year-month add");
check(yearMonth.daysInMonth + " " + yearMonth.monthCode, "31 M05", "year-month fields");
check(yearMonth.toPlainDate({ day: 40 }).toString(), "2020-05-31", "year-month toPlainDate");
throws(RangeError, function () { yearMonth.until("2021-01", { largestUnit: "day" }); }, "days are disallowed");
var monthDay = Temporal.PlainMonthDay.from("--02-29");
check(monthDay.toPlainDate({ year: 2021 }).toString(), "2021-02-28", "month-day toPlainDate");
check(monthDay.toString(), "02-29", "month-day toString");
check(Temporal.PlainDate.from("2020-07-04").toPlainMonthDay().equals("--07-04"), true, "toPlainMonthDay");

check(typeof Temporal.Now.timeZoneId(), "string", "Now.timeZoneId");
check(Temporal.Now.instant().epochNanoseconds > 1600000000000000000n, true, "Now.instant");
check(Temporal.Now.plainDateISO("UTC") instanceof Temporal.PlainDate, true, "Now.plainDateISO");
check(new Date(86400000).toTemporalInstant().toString(), "1970-01-02T00:00:00Z", "toTemporalInstant");
throws(RangeError, function () { new Date(NaN).toTemporalInstant(); }, "invalid Date");
check(Object.getOwnPropertyNames(Temporal).length, 9, "namespace members");
print("ok");
