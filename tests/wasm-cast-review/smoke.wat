;; expect: trap cast failure
(module
  (type $A (struct (field i32)))
  (type $B (struct (field f64)))
  (func $mk (param i32) (result anyref)
    (if (result anyref) (local.get 0)
      (then (struct.new $A (i32.const 7)))
      (else (struct.new $B (f64.const 1)))))
  (func (export "wasi:cli/run@0.2.1#run") (result i32)
    (struct.get $A 0 (ref.cast (ref $A) (call $mk (i32.const 0))))
    drop
    (i32.const 0)))
