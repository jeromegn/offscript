// Intl.Collator and String.prototype.localeCompare over ICU4X's collator
// (crates/intl/collator.rs).
const words = ['zebra', 'Äpfel', 'apple', 'Zoo', 'ähnlich', 'äb', 'résumé', 'resume', 'Resume'];
console.log([...words].sort(new Intl.Collator('en').compare).join(' '));
console.log([...words].sort(new Intl.Collator('sv').compare).join(' '));
console.log([...words].sort((a, b) => a.localeCompare(b)).join(' '));

// Canonically equivalent strings compare equal, as before.
console.log('é'.localeCompare('é'), 'Å'.localeCompare('Å'), 'a'.localeCompare('b'), 'b'.localeCompare('a'));

// Sensitivity, numeric and caseFirst.
for (const sensitivity of ['base', 'accent', 'case', 'variant']) {
  const compare = new Intl.Collator('en', { sensitivity }).compare;
  console.log(sensitivity, compare('a', 'á'), compare('a', 'A'), compare('a', 'b'));
}
console.log(['10', '9', '2', '1'].sort(new Intl.Collator('en', { numeric: true }).compare).join(','));
console.log(['10', '9', '2', '1'].sort(new Intl.Collator('en-u-kn').compare).join(','));
console.log(['a', 'A', 'b', 'B'].sort(new Intl.Collator('en', { caseFirst: 'upper' }).compare).join(','));
console.log(['a', 'A', 'b', 'B'].sort(new Intl.Collator('en', { caseFirst: 'lower' }).compare).join(','));
console.log(new Intl.Collator('en', { ignorePunctuation: true }).compare('a-b', 'ab'));
console.log(new Intl.Collator('th').resolvedOptions().ignorePunctuation);

// Collations and usage.
// ICU4X's compiled data has no search collations, so usage "search" sorts
// like "sort" (docs/intl.md).
console.log(['AE', '\u00c4'].sort(new Intl.Collator('de').compare).join(','), new Intl.Collator('de', { usage: 'search' }).resolvedOptions().usage);
console.log(new Intl.Collator('de-u-co-phonebk').resolvedOptions().collation, new Intl.Collator('en-u-co-phonebk').resolvedOptions().collation);
console.log(JSON.stringify(new Intl.Collator('de-DE-u-co-phonebk-kn-kf-upper').resolvedOptions()));
console.log(JSON.stringify(new Intl.Collator().resolvedOptions()));
console.log(Intl.Collator.supportedLocalesOf(['de', 'xx', 'fr-CA']).join());

// The bound compare function and its errors.
const compare = new Intl.Collator('en').compare;
console.log(typeof compare, compare.length, JSON.stringify(compare.name), compare === new Intl.Collator('en').compare);
try { Intl.Collator.prototype.compare; } catch (error) { console.log(error.constructor.name); }
try { 'a'.localeCompare('b', 'not a locale!'); } catch (error) { console.log(error.constructor.name); }
console.log('a'.localeCompare('b', 'de', { sensitivity: 'base' }), 'a'.localeCompare('A', 'de', { sensitivity: 'base' }));
console.log('\ud800'.localeCompare('\ud800'), ''.localeCompare('a'));
