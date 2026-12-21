// based 0.2.0, MIT. See LICENSE-based. Keep the CLI usable without a package cache.
#let codec = plugin("based.wasm")
#let flags = bytes((0, 0))
#let decode(text) = codec.decode64(bytes(text.trim("=", at: end)), flags)
#let encode(text) = str(codec.encode64(bytes(text), bytes((1, 0))))
