// Two item layouts make quote eligible for Tier 2. Keep property reads
// outside the express branch so traffic changes just its direction.
function quote(item, options) {
  const amount = item.price * item.units;
  const tax = item.tax;
  const rebate = item.rebate;
  const fee = options.fee;
  const credit = item.credit;
  const postage = item.postage;
  let total;
  if (item.express) {
    total = amount + 2 * postage + tax;
  } else {
    total = amount + postage - tax;
  }
  if (rebate !== undefined) total -= rebate;
  if (fee !== undefined) total += fee;
  if (credit !== undefined) total -= credit;
  return total;
}

const options = { currency: "USD" };

export default {
  fetch(req) {
    const fast = !req.url.endsWith("/slow");
    const item = { price: 11, units: 3, tax: 2, postage: 5, express: fast };
    const other = {
      express: req.url.endsWith("/mixed") ? false : fast,
      postage: 5, tax: 2, units: 3, price: 11,
    };
    let sum = 0;
    for (let i = 0; i < 4096; i++) sum += quote(i % 2 ? item : other, options);
    return new Response(String(sum));
  },
};
