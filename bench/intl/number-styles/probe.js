// Small, reproducible option-surface probe. Each line is independently caught.
function log() { print(Array.prototype.join.call(arguments, ' ')); }
const locales = ['en-US', 'de', 'fr', 'ja', 'pl', 'ru', 'ar-EG', 'hi'];
for (const locale of locales) {
  for (const currencyDisplay of ['symbol', 'narrowSymbol', 'code', 'name']) {
    for (const currencySign of ['standard', 'accounting']) {
      const options = {style: 'currency', currency: 'USD', currencyDisplay, currencySign};
      try {const f = new Intl.NumberFormat(locale, options); log(locale, currencyDisplay, currencySign, JSON.stringify([f.format(-1234.5),f.format(1),f.formatToParts(-1234.5)]));}
      catch(e) {print(locale, currencyDisplay, currencySign, e.name, e.message);}
    }
  }
  for (const unit of ['kilometer', 'second', 'liter', 'acre', 'gram']) {
    for (const unitDisplay of ['short', 'narrow', 'long']) {
      try {const f = new Intl.NumberFormat(locale, {style: 'unit', unit, unitDisplay}); log(locale, unit, unitDisplay, JSON.stringify([f.format(1),f.format(2),f.format(5),f.formatToParts(-1.5)]));}
      catch(e) {print(locale, unit, unitDisplay, e.name, e.message);}
    }
  }
}
