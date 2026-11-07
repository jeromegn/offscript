// Region/script aliases are generated from the build's likely-subtag data.
function check(value, message) { if (!value) throw new Error(message); }
var tags = ['en', 'en-US', 'en-GB', 'de-AT', 'zh-TW', 'zh-Hant', 'sr-Latn'];
for (var tag of tags) {
    var supported = Intl.NumberFormat.supportedLocalesOf([tag], {localeMatcher: 'lookup'});
    check(supported.length === 1 && supported[0] === tag, 'supported ' + tag);
    var locale = new Intl.NumberFormat(tag, {localeMatcher: 'lookup'}).resolvedOptions().locale;
    check(typeof locale === 'string' && locale.length > 0, 'resolved ' + tag);
}
check(Intl.NumberFormat.supportedLocalesOf(['qaa-Qaaa-QM']).length === 0, 'unsupported');
check(Intl.NumberFormat.supportedLocalesOf(['en-US-u-nu-latn'])[0] === 'en-US-u-nu-latn', 'extensions');
check(Intl.getCanonicalLocales('EN-us')[0] === 'en-US', 'case fallback');
check(Intl.getCanonicalLocales('iw-IL')[0] === 'he-IL', 'alias fallback');
var rejected = false;
try { Intl.getCanonicalLocales('en-abcde-abcde'); } catch (e) { rejected = e instanceof RangeError; }
check(rejected, 'duplicate variant fallback');
print('intl build locales ok');
