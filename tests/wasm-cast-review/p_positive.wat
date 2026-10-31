;; expect: 0
(module
  (type $A (struct (field $a (mut i32))))
  (func $f (export "f") (param $x anyref) (result i32)
    (if (result i32) (ref.test (ref $A) (local.get $x))
      (then (struct.get $A 0 (ref.cast (ref $A) (local.get $x))))
      (else (i32.const -1))))
  (func (export "wasi:cli/run@0.2.1#run") (result i32)
    (drop (call $f (struct.new $A (i32.const 3)))) (i32.const 0))
)
