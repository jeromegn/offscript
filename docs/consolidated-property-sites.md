# Property reads in consolidated units

When a server's hot functions settle, a worker compiles them again in larger units
([promoted code](promoted-code.md)). By then every property site has an inline cache
that says what it saw. The new code tests for that first, in line, and calls the
runtime for anything else (`src/lookups/compact_ic.rs`).

| The site's cache says | In line |
| --- | --- |
| An own property at a slot, for one or two shapes | Compare the shape, load the slot |
| A getter of the object itself | Compare the shape, call the getter |
| A property or getter of the direct prototype | Compare both shapes, load the prototype's slot |
| **Nothing has the name** | Compare the shape, then check the proof in the cache: the watch epoch and the identity of the first prototype |

Two more kinds of site qualify:

- **The object is not in a variable**, as in `f().value` or the second read of
  `a.b.c`. The site keeps it in a local while it tests it.
- **The object is a collection.** Methods of a `Map`, `Set`, `WeakMap`, `RegExp` or another
  object with an internal value were always left to the runtime. They now follow the row for
  the direct prototype. Proxies, typed arrays and boxed strings read
  properties in their own way and still go to the runtime.

A cached absence is a proof only while no watched prototype changes. Adding a
property to one, or replacing a prototype, advances the watch epoch, and the site
asks the runtime again. It also compares the number of the first prototype, because
objects of one shape can have different prototypes.

The cost is code: such a test takes 40 to 90 bytes per site. Only sites that ran
get one, at most 40 per function and 640 per unit.

Next HTML with one worker takes 0.6% fewer instructions with the absences, the
objects outside variables and the collections in line. Its throughput does not change
measurably.

Tests: `tests/js/wave14-property-sites.js`, and the unit tests in `compact_ic.rs`.
