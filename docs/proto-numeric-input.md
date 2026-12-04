# Numeric input to `encodeProto`

Numeric fields accept numbers, bigints and strings that parse in full. A decoded `Long` can be re-encoded in a 64-bit integer field. Its words must be 32-bit integers and `unsigned` must be a boolean. Omit a field or pass `null` or `undefined` to leave it off the wire.

Integer fields require an exact integer in range. Integer strings are parsed from their digits, so precision beyond `2**53` survives and fractions that round to integers still throw. Enums follow the `int32` rules. Float fields round to their declared width and accept explicit NaN and infinities. Finite values that would overflow to infinity throw.

## The matrix

`sint32` and `sint64` follow their signed integer columns. The schema has no examples of those fields, so the writer tests cover them directly. `exact on the wire` means the full 64-bit value is encoded and the read path returns a `Long`.

| input | `int32` `sfixed32` | `uint32` `fixed32` | `int64` `sfixed64` | `uint64` `fixed64` | `float` | `double` |
|---|---|---|---|---|---|---|
| `''` | throws | throws | throws | throws | throws | throws |
| `'  '` | throws | throws | throws | throws | throws | throws |
| `'12'` | `12` | `12` | `12` | `12` | `12` | `12` |
| `'0x10'` | `16` | `16` | `16` | `16` | `16` | `16` |
| `'1e2'` | `100` | `100` | `100` | `100` | `100` | `100` |
| `'12.0'` / `'+12'` | `12` | `12` | `12` | `12` | `12` | `12` |
| `'9007199254740992.0'` | throws | throws | exact on the wire | exact on the wire | `2**53` | `2**53` |
| `'1.0000000000000000001'` | throws | throws | throws | throws | `1` | `1` |
| `'1e-400'` | throws | throws | throws | throws | `0` | `0` |
| `'12.5'` | throws | throws | throws | throws | `12.5` | `12.5` |
| `'abc'` | throws | throws | throws | throws | throws | throws |
| `'9007199254740993'` | throws | throws | exact on the wire | exact on the wire | `9007199254740992` | `9007199254740992` |
| `null` | absent | absent | absent | absent | absent | absent |
| `undefined` | absent | absent | absent | absent | absent | absent |
| `true` / `false` | throws | throws | throws | throws | throws | throws |
| `[]` / `[5]` | throws | throws | throws | throws | throws | throws |
| `{}` | throws | throws | throws | throws | throws | throws |
| `{ low, high }` without `unsigned` | throws | throws | throws | throws | throws | throws |
| a `Long` with a fractional word | throws | throws | throws | throws | throws | throws |
| `'0e100'` | `0` | `0` | `0` | `0` | `0` | `0` |
| `' 12 '` | `12` | `12` | `12` | `12` | `12` | `12` |
| `' NaN '` | throws | throws | throws | throws | `NaN` | `NaN` |
| `'-0000012.000'` | `-12` | throws | `-12` | throws | `-12` | `-12` |
| a decoded `Long` | throws | throws | its value | its value | its value | its value |
| `12n` | `12` | `12` | `12` | `12` | `12` | `12` |
| `1.5` / `-1.5` | throws | throws | throws | throws | `1.5` / `-1.5` | `1.5` / `-1.5` |
| `NaN` | throws | throws | throws | throws | `NaN` | `NaN` |
| `Infinity` / `-Infinity` | throws | throws | throws | throws | `±Infinity` | `±Infinity` |
| `-1` | `-1` | throws | `-1` | throws | `-1` | `-1` |
| `2**53` | throws | throws | exact on the wire | exact on the wire | `2**53` | `2**53` |
| `2**63` | throws | throws | throws | exact on the wire | `2**63` | `2**63` |
| `1e300` | throws | throws | throws | throws | throws | `1e300` |
| `'1e400'` | throws | throws | throws | throws | throws | throws |
| `10n ** 400n` | throws | throws | throws | throws | throws | throws |
| `'Infinity'` | throws | throws | throws | throws | `Infinity` | `Infinity` |
| `FLT_MAX` (`3.4028234663852886e38`) | throws | throws | throws | throws | `FLT_MAX` | `FLT_MAX` |
| just above `FLT_MAX` | throws | throws | throws | throws | throws | that double |

## Errors

Rejections use `Error` with `invalid <type>: <value>`. Parser errors name the declared type and quote strings, including fractional integer strings such as `invalid sfixed32: "12.5"`. Rejected booleans and arrays render as `boolean` and `object`. Errors raised by Buf's writer use its underlying width, such as `int32` for `sfixed32` or `float32` for `float`.

[The writer](../ts/proto-reader.ts) implements these rules for the generated codecs. [The numeric input tests](../tests/proto-numeric-input.test.ts) cover scalar parsing and compare wide encodings against bigint inputs.
