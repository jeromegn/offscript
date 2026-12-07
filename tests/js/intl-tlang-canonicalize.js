// tlang in -t- is a full Unicode language identifier (UTS #35 Annex C):
// script, region, complex region, variant, language-variant and sgn rules
// apply, as do unregistered 5-8 letter languages. Each line checks the
// result is idempotent and that Intl.Locale agrees.
var tags = [
    "en-t-en-dd", "en-t-en-qaai", "en-t-ja-latn-hepburn-heploc", "en-t-en-arevela",
    "en-t-aa-saaho", "en-t-sgn-us", "en-t-und-su", "en-t-ru-su", "en-t-hy-su",
    "en-t-und-an", "und-SU", "ru-SU", "hy-SU", "und-AN", "en-t-en-dd-m0-names",
    "en-t-en-dd-s0-ascii", "en-t-abcde-us", "en-t-abcde-SU", "abcde-SU",
    "en-t-abcde-qaai", "en-t-abcde-hepburn-heploc", "en-t-abcde-arevela",
    "abcde-arevela", "en-t-abcde-an", "abcde-an", "en-t-iw", "en-t-mo",
    "en-t-hy-arevela", "en-t-abcde-x-t-und", "en-t-en-x-t-und", "abcde-t-abcdef-dd",
    "en-u-ca-gregory-t-en-dd", "en-a-tt-t-abcde", "en-t-und-saaho", "und-saaho",
    "en-t-sgn-gr", "en-t-zh-guoyu", "en-t-sh", "en-t-abcde-saaho", "en-t-sgn-dd",
];
for (var tag of tags) {
    var c;
    try { c = Intl.getCanonicalLocales(tag)[0]; } catch (e) { c = String(e); }
    var again; try { again = Intl.getCanonicalLocales(c)[0]; } catch (e) { again = String(e); }
    var loc; try { loc = new Intl.Locale(tag).toString(); } catch (e) { loc = String(e); }
    print(tag + " -> " + c + (again === c ? "" : " AGAIN " + again) + (loc === c ? "" : " LOCALE " + loc));
}
