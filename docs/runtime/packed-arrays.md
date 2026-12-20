# Packed primitive arrays

Clojure's primitive arrays are packed WasmGC arrays
([ADR-0003](../adr/0003-clojure-numeric-tower.md) "Types", #336).

| Constructor | Storage | `aget` returns | `aset` converts with |
| --- | --- | --- | --- |
| `byte-array` | `i8` | long | `byte` |
| `short-array` | `i16` | long | `short` |
| `int-array` | `i32` | long | `int` |
| `float-array` | `f32` | double | `unchecked-float` |
| `long-array` | `i64` | long | `long` |
| `double-array` | `f64` | double | `double` |
| `boolean-array` | `i8` | boolean | requires a boolean |
| `char-array` | `i16` | one-unit string | requires one UTF-16 unit |

Numeric elements are signed. A packed array is a `PACKED` struct
holding its storage and an identity UID ([ABI v3](abi-v3.md)), so `hash`,
`identical?` and printing treat it as an object with an identity.

## Constructors

Each takes `size-or-seq`, or `size` and `init-val-or-seq`, as in Clojure:

- A number makes a zeroed array of that many elements. A lone size converts
  as Java's `Number.intValue` does, unchecked, so 2.5 makes two elements,
  4294967297 makes one and `##NaN` none; a size with a fill value is checked,
  as Clojure's `RT.intCast` does, so `(int-array 4294967297 0)` throws
  "integer overflow". A negative size throws its value, "-1", as Java's
  `NegativeArraySizeException` does. Sizes beyond 1,000,000 throw "Array
  length out of range: 2147483647", the same resource bound as JS arrays
  ([arrays](arrays.md)), where the JVM runs out of memory.
- A sequence makes an array of its elements; nil makes an empty one.
- With a size, a scalar of the element type fills the array. A sequence fills elements
  until it or the array ends; the rest stay zero.

The zero values for boolean and character storage are false and U+0000.
A one-argument `(char-array "ab")` copies two units. A two-argument
`(char-array 3 "x")` fills three positions with the same unit.

Numeric elements from a sequence or a fill value are stored with the unchecked cast, as
Java's `Number.byteValue` and the like convert them: `(byte-array [200])` holds
-56, `(int-array [3e10])` holds 2147483647 and `(float-array [1e300])` holds
`##Inf`. A non-number throws, for example "unchecked-long requires a number
operand".

`int-array` is the patched ClojureScript declaration
(`dependency-3840-int-array-patch.json`); the others are in core's appendix
(`exact-integers.sus`). They call the private `suss.bootstrap/packed-array`,
the runtime's `packed-array-new`, and `suss.bootstrap/packed-store`, its
`packed-array-store`.

## Access

- `aget`'s index is `(int i)`, as Clojure's inline `aget` casts it, so 1.5
  reads element 1. An index outside the array throws "Index 5 out of bounds
  for length 3", as Java does.
- `aset` converts its value with the cast in the table and returns the stored
  value. A narrow integer array checks the range: `(aset (byte-array 1) 0 200)`
  throws "Value out of range for byte: 200", and an `int-array` throws "integer
  overflow" for a long beyond 32 bits, as `int` does. A `float-array` rounds, so
  1e300 stores `##Inf`.
- `alength`, `aclone` and the `length` property work as for JS arrays. Packed
  arrays have no other properties; setting one throws.

`array?` is true of packed arrays, so core's `seq`, `count`, `nth`, `get`,
`contains?`, `reduce` and `into` read them as ClojureScript reads arrays. `get`
gives nil for an index outside an array, or a key that isn't a number, as
Clojure's `RT.get` does, for JS arrays too. `vec` copies a packed array, as
Clojure's `vec` of a primitive array does, where it aliases a JS array, and
`vector` and `array-map` copy arguments applied from one, so no collection
keeps packed storage. Macro expansions can return sequences over packed
arrays.

## Types, strings and printing

`type` gives one value per element type. Its name, for `str`, `class-name` and
the printer, is the JVM's array class name: `[B`, `[S`, `[I`, `[F`, `[J`,
`[D`, `[Z` or `[C`, so `(str (type (long-array 1)))` is "class [J". Calling it throws. `str` is Java's
`Object.toString` of an array, and `pr` is Clojure's `#object` form for one,
whose class name prints as a string:

```clojure
(str (long-array 1))     ;=> "[J@1"
(pr-str (long-array 1))  ;=> "#object[\"[J\" 0x1 \"[J@1\"]"
```

As elsewhere, the hash is Suss's identity hash, not the JVM's
`identityHashCode` ([printing](printing.md)).

## Differences from Clojure

- `aget` returns a long or a double, never a boxed `Byte`, `Short`, `Integer`
  or `Float`, and a `float-array` element is a double rounded to binary32, so
  it prints as `0.10000000149011612` where Clojure prints `0.1`.
- `aset` converts with the element type's cast. In Clojure,
  `(aset (byte-array 1) 0 1)` and `(aset (long-array 1) 0 1.5)` fail
  reflection, as there is no `aset` for a long and a byte array; Clojure code
  uses `aset-byte` or a cast.
- A packed array's type value is a function value, as the JS `Array` type's
  is: it prints as `#object[[J]` where Clojure 1.12 prints `long/1`, `fn?` is
  true of it, and `instance?` with it throws, as with other type values that
  have no Suss descriptor.
- Use `aset` with the typed array in place of JVM overloads such as `aset-int`.

## Array casts

`bytes`, `shorts`, `ints`, `longs`, `floats`, `doubles`, `booleans` and `chars` check a packed
array's class and return the original array. They also accept nil. A mismatch
throws. Use a constructor such as `int-array` to convert values. An
object array of booleans or characters fails the corresponding packed cast.
