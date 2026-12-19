// A pair of own undefined slots may skip two callbacks. A hit on only
// one field must run the entire sequence in order.
function notify(hooks) {
  if (hooks.first) hooks.first()
  if (hooks.second) hooks.second()
}
const hooks = { first: undefined, second: undefined }
for (let i = 0; i < 20; i++) notify(hooks)
let events = ''
hooks.first = function () {
  events += 'a'
  this.second = () => { events += 'b' }
}
notify(hooks)
hooks.first = undefined
notify(hooks)
let reads = 0
Object.defineProperty(hooks, 'first', {
  get() {
    reads++
    this.second = () => { events += 'c' }
    return undefined
  }
})
notify(hooks)
notify(Object.create({ second() { events += 'd' } }))
if (events !== 'abbcd' || reads !== 1) throw new Error('incorrect callback order')
console.log('ok')
