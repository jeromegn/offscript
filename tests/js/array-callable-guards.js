// Exercise the same typeof site on compact objects and plain arrays. A
// prototype change or an own key must invalidate any absence proof.
function callable(value) {
  return typeof value.refresh === 'function'
}
function check(result) {
  if (!result) throw new Error('incorrect array property guard')
}
const a = []
const b = []
for (let i = 0; i < 12; i++) {
  check(!callable(a))
  check(!callable({}))
}
Array.prototype.refresh = function () {}
check(callable(a))
a.refresh = false
check(!callable(a))
delete a.refresh
check(callable(a))
delete Array.prototype.refresh
check(!callable(b))

let reads = 0
const proto = Object.create(Array.prototype)
Object.setPrototypeOf(b, proto)
check(!callable(b))
Object.defineProperty(proto, 'refresh', {
  get() {
    reads++
    check(this === b)
    return () => {}
  },
  configurable: true
})
check(callable(b))
check(reads === 1)
delete proto.refresh
check(!callable(b))
Object.setPrototypeOf(b, new Proxy({}, {
  get(_, key, receiver) {
    check(key === 'refresh' && receiver === b)
    reads++
    return () => {}
  }
}))
check(callable(b))
check(reads === 2)
check(!callable([]))
const indexCallable = value => typeof value[0] === 'function'
check(!indexCallable([]))
check(indexCallable([() => {}]))
console.log('ok')
