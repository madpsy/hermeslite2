// The word table of JS8's dense text (js8_jsc_data.cpp of the receiver's sources, 278,000 lines) made from the server's
// list, the same words in the same order: node words.mjs WORDS.txt OUT.cpp
import { readFileSync, writeFileSync } from 'node:fs';

const [, , from, to] = process.argv;
const words = readFileSync(from, 'utf8').split('\n').map((w) => (w === '\\n' ? '\n' : w === '\\\\' ? '\\' : w));
if (words.at(-1) === '' && words.length === 262145) words.pop();
if (words.length !== 262144) throw new Error(`${words.length} words`);
const octal = (w) => [...Buffer.from(w, 'latin1')].map((b) => (b >= 32 && b < 127 && b !== 34 && b !== 92 && b !== 63 ? String.fromCharCode(b) : `\\${b.toString(8).padStart(3, '0')}`)).join('');
let at = 0;
const offsets = words.map((w) => { const o = at; at += Buffer.byteLength(w, 'latin1') + 1; return o; });
writeFileSync(to, `// Made by web/js8/words.mjs from the js8 crate's data/words.txt (JS8Call's jsc_map.cpp, (C) 2018 Jordan Sherer, KN4CRD,
// GNU GPL v3): don't edit.
#include <cstddef>
#include <cstdint>
namespace skimmer::js8::jsc {
extern const std::size_t WORD_COUNT = 262144;
extern const char WORDS[] =
${words.map((w) => `"${octal(w)}\\000"`).join('\n')};
extern const std::uint32_t WORD_OFFSETS[262144] = {
${offsets.join(',\n')}
};
}  // namespace skimmer::js8::jsc
`);
