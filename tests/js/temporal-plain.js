// Temporal.PlainDate, PlainTime and PlainDateTime (docs/temporal.md).
function check(actual, expected, what) {
  if (actual !== expected) throw new Error(what + ": expected " + expected + ", got " + actual);
}
function throws(type, f, what) {
  try { f(); } catch (e) { if (e instanceof type) return; throw new Error(what + ": wrong error " + e); }
  throw new Error(what + ": no error");
}

var date = new Temporal.PlainDate(2020, 2, 29);
check(date.toString(), "2020-02-29", "date toString");
check(date.add({ years: 1 }).toString(), "2021-02-28", "constrained add");
throws(RangeError, function () { date.add({ years: 1 }, { overflow: "reject" }); }, "rejected add");
check(date.dayOfWeek + "/" + date.dayOfYear + "/" + date.weekOfYear + "/" + date.monthCode, "6/60/9/M02", "calendar fields");
check(date.inLeapYear, true, "inLeapYear");
check(date.era, undefined, "ISO has no era");
check(date.calendarId, "iso8601", "calendarId");
check(Temporal.PlainDate.from({ year: 2021, month: 13, day: 40 }).toString(), "2021-12-31", "constrained bag");
throws(RangeError, function () { Temporal.PlainDate.from({ year: 2021, month: 13, day: 1 }, { overflow: "reject" }); }, "rejected bag");
throws(TypeError, function () { Temporal.PlainDate.from({ year: 2021, day: 1 }); }, "missing month");
throws(RangeError, function () { new Temporal.PlainDate(2020, 1, 1, "gregory"); }, "unsupported calendar");
check(date.since("2019-01-01", { largestUnit: "month" }).toString(), "P13M28D", "since");
check(date.toString({ calendarName: "always" }), "2020-02-29[u-ca=iso8601]", "calendarName");

var time = Temporal.PlainTime.from("12:34:56.789");
check(time.round({ smallestUnit: "minute" }).toString(), "12:35:00", "time round");
check(time.with({ hour: 99 }).hour, 23, "constrained with");
check(time.add({ hours: 12 }).toString(), "00:34:56.789", "time wraps");
check(time.toString({ smallestUnit: "second" }), "12:34:56", "time toString");

var dateTime = date.toPlainDateTime(time);
check(dateTime.toString(), "2020-02-29T12:34:56.789", "combined");
check(dateTime.until("2021-01-01T00:00", { largestUnit: "month" }).toString(), "P10M2DT11H25M3.211S", "until");
check(dateTime.round({ smallestUnit: "day" }).toString(), "2020-03-01T00:00:00", "round to day");
check(dateTime.toPlainDate().equals(date), true, "toPlainDate");
check(Temporal.PlainDateTime.compare(dateTime, date), 1, "compare with a date");
check(Temporal.Duration.from("P1Y").total({ unit: "day", relativeTo: { year: 2020, month: 1, day: 1 } }), 366, "relativeTo bag");

// PrepareCalendarFields reads in alphabetical order and converts as it goes.
var reads = [];
var bag = {};
["year", "month", "day", "hour"].forEach(function (name) {
  Object.defineProperty(bag, name, { get: function () { reads.push(name); return 1; } });
});
Temporal.PlainDateTime.from(bag);
check(reads.join(), "day,hour,month,year", "field read order");
print("ok");
