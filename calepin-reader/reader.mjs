// The Typst byte protocol also works in a browser or worker. Compile once,
// then create a separate WASM instance for each immutable notebook.
const encoder = new TextEncoder();
const decoder = new TextDecoder("utf-8", { fatal: true });

export async function createReader(wasm) {
  const module = wasm instanceof WebAssembly.Module ? wasm : await WebAssembly.compile(wasm);
  return function open(input) {
    let args, result;
    const { exports } = new WebAssembly.Instance(module, {
      typst_env: {
        wasm_minimal_protocol_write_args_to_buffer(ptr) {
          new Uint8Array(exports.memory.buffer, ptr, args.byteLength).set(args);
        },
        wasm_minimal_protocol_send_result_to_host(ptr, length) {
          result = new Uint8Array(exports.memory.buffer, ptr, length).slice();
        },
      },
    });
    function call(fn, bytes) {
      args = bytes;
      try {
        if (fn(bytes.byteLength)) throw new Error(decoder.decode(result));
        return result;
      } finally {
        args = result = undefined;
      }
    }
    const json = value => encoder.encode(JSON.stringify(value));
    const query = (op, key, extra) => JSON.parse(decoder.decode(
      call(exports.query, json({ op, key, ...extra })),
    ));
    const bytes = typeof input === "string" ? encoder.encode(input)
      : input instanceof Uint8Array ? input : new Uint8Array(input);
    call(exports.init, bytes);
    const { dialect, store, generation } = query("info");
    return Object.freeze({
      dialect, generation,
      cells: () => query("list"),
      describe: key => query("describe", key),
      metadata: key => key === undefined ? query("metadata") : query("cell_metadata", key),
      source: key => query("source", key),
      outputs: key => query("outputs", key),
      restore: key => query("restore", key),
      isStale: (key, source) => query("stale", key, { source }),
      value: (key, fallback) => Object.hasOwn(store, key) ? structuredClone(store[key]) : fallback,
      file: name => call(exports.file, encoder.encode(name)),
      image(key, index = 0, web = true) {
        const frame = call(exports.image, json({ key, index, web }));
        const split = 1 + frame[0];
        return { mime: decoder.decode(frame.subarray(1, split)), bytes: frame.subarray(split) };
      },
    });
  };
}
