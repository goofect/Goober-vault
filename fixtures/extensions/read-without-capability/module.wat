(module
  (import "notes_host" "request" (func $request (param i32 i32) (result i64)))
  (memory (export "memory") 1)
  (data (i32.const 64) "\7b\22op\22\3a\22note.read\22\2c\22note\22\3a\22item.md\22\7d")
  (func (export "alloc") (param i32) (result i32) (i32.const 1024))
  (func (export "run_item") (param i32 i32) (result i64)
    (call $request (i32.const 64) (i32.const 35)))
)
