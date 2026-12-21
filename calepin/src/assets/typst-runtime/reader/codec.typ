#let reader = plugin("reader.wasm")
#let decode(text) = reader.decode64(bytes(text))
#let encode(text) = str(reader.encode64(bytes(text)))
