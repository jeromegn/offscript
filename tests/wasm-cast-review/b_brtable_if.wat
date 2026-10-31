;; expect: trap cast failure
(module
  (type $A (struct (field $a (mut i32))))
  (type $B (struct (field $b (mut i64)) (field $b2 (mut i64))))
  (type $P (sub (struct (field $p (mut i32)))))
  (type $Q (sub $P (struct (field $p (mut i32)) (field $q (mut i32)))))
  (type $Arr8 (array (mut i8)))
  (type $Arr64 (array (mut i64)))
  (type $ArrRef (array (mut anyref)))
  (tag $t)
  (func $throw (throw $t))
  ;; 0 -> A, 1 -> B, 2 -> null, 3 -> i31, 4 -> Q
  (func $mk (param $k i32) (result anyref)
    (if (i32.eq (local.get $k) (i32.const 0)) (then (return (struct.new $A (i32.const 11)))))
    (if (i32.eq (local.get $k) (i32.const 1)) (then (return (struct.new $B (i64.const 0x1111111111) (i64.const 0x2222222222)))))
    (if (i32.eq (local.get $k) (i32.const 2)) (then (return (ref.null any))))
    (if (i32.eq (local.get $k) (i32.const 3)) (then (return (ref.i31 (i32.const 12345)))))
    (struct.new $Q (i32.const 5) (i32.const 6)))
  (func $f (param $x anyref) (param $sel i32) (result i32)
    (block $out
      (local.get $x) (ref.test (ref $A)) (i32.eqz)
      (if (then
          (br_table 0 1 (local.get $sel))))
      (return (struct.get $A 0 (ref.cast (ref $A) (local.get $x)))))
    (i32.const 99))
  (func (export "wasi:cli/run@0.2.1#run") (result i32)
    (drop (call $f (call $mk (i32.const 1)) (i32.const 0))) (i32.const 0))
)
