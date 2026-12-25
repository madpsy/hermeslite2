// The packet receiver, for the browser (scripts/wasm.mjs).
import { buildWasm } from './wasm.mjs';

buildWasm('packet', { simd: true });
