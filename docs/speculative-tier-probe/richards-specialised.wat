  (func $fs_scalar_body_function-353
    (param $parentScope (ref  $Scope))
    (param $this anyref)
    (param $fs_scalar_arg0 anyref)
    (param $fs_scalar_arg1 anyref)
    (param $fs_scalar_arg2 anyref)
    (param $fs_scalar_arg3 anyref)
    (param $fs_scalar_count i32)
    (param $meta anyref)
    (result anyref )
    (local $scope (ref  $Scope))
    (local $assigned-1 anyref)
    (local $receiver-1 anyref)
    (local $callee-1 anyref)
    (local $receiver-2 anyref)
    (local $assigned-2 anyref)
    (local $receiver-3 anyref)
    (local $assigned-3 anyref)
    (local $receiver-4 anyref)
    (local $assigned-4 anyref)
    (local $receiver-5 anyref)
    (local $callee-2 anyref)
    (local $receiver-6 anyref)
    (local $fs_frame_budget i32)
    (local $fs_direct_callee (ref null $Function))
    (local $fs_direct_result anyref)
    (local $fs_direct_number f64)

    (local $spec_receiver anyref)
    (local $spec_object (ref null $Object))
    (local $spec_shape (ref null $PropertyShape))
    (local $spec_key i32)
    (local $spec_site i32)
    (local $spec_value anyref)
    call $fs_local_call_enter
    local.set $fs_frame_budget
    local.get $this
    ref.test nullref
    if $fs_control_306
      global.get $global_this
      local.set $this
    else
      local.get $this
      ref.test (ref  $Object)
      i32.eqz
      if $fs_control_307
        local.get $this
        global.get $fs_sloppy_receiver_ref
        call_ref $fs_sloppy_receiver_type
        local.set $this
      end
    end
    local.get $parentScope
    local.set $scope
global.get $spec_scheduler_shape i32.eqz if
 i32.const -1 global.set $spec_scheduler_shape
 block $spec_calibration_spec_scheduler_shape
 local.get $this local.tee $spec_receiver ref.test (ref $Object) i32.eqz br_if $spec_calibration_spec_scheduler_shape
 local.get $spec_receiver ref.cast (ref $Object) local.tee $spec_object struct.get $Object $value ref.is_null i32.eqz br_if $spec_calibration_spec_scheduler_shape
 local.get $spec_object struct.get $PropertyMap $shape local.tee $spec_shape ref.is_null br_if $spec_calibration_spec_scheduler_shape
 local.get $spec_shape struct.get $PropertyShape $attributes ref.is_null i32.eqz br_if $spec_calibration_spec_scheduler_shape
local.get $spec_object struct.get $PropertyMap $size i32.const 3 i32.le_u br_if $spec_calibration_spec_scheduler_shape
 local.get $spec_shape struct.get $PropertyShape $keys i32.const 3 array.get $I32Array i32.const 23816 i32.ne br_if $spec_calibration_spec_scheduler_shape
local.get $spec_object struct.get $PropertyMap $size i32.const 4 i32.le_u br_if $spec_calibration_spec_scheduler_shape
 local.get $spec_shape struct.get $PropertyShape $keys i32.const 4 array.get $I32Array i32.const 419808 i32.ne br_if $spec_calibration_spec_scheduler_shape
local.get $spec_object struct.get $PropertyMap $size i32.const 5 i32.le_u br_if $spec_calibration_spec_scheduler_shape
 local.get $spec_shape struct.get $PropertyShape $keys i32.const 5 array.get $I32Array i32.const 419828 i32.ne br_if $spec_calibration_spec_scheduler_shape
local.get $spec_shape struct.get $PropertyShape $id i32.const 1 i32.add global.set $spec_scheduler_shape end end
global.get $spec_tcb_shape i32.eqz if
 i32.const -1 global.set $spec_tcb_shape
 block $spec_calibration_spec_tcb_shape
 local.get $this local.set $spec_receiver
 block $spec_done_431356 block $spec_miss_431356
 local.get $spec_receiver ref.test (ref $Object) i32.eqz br_if $spec_miss_431356
 local.get $spec_receiver ref.cast (ref $Object) local.tee $spec_object struct.get $Object $value ref.is_null i32.eqz br_if $spec_miss_431356
 local.get $spec_object struct.get $PropertyMap $shape local.tee $spec_shape ref.is_null br_if $spec_miss_431356
 local.get $spec_shape struct.get $PropertyShape $id i32.const 1 i32.add global.get $spec_scheduler_shape i32.ne br_if $spec_miss_431356
 local.get $spec_object struct.get $PropertyMap $values i32.const 3 array.get $PropertyValuesArray local.set $spec_value br $spec_done_431356 end local.get $spec_receiver i32.const 23816 i32.const 431356 call $fs_unit_read_at local.set $spec_value end
local.get $spec_value local.tee $spec_receiver ref.test (ref $Object) i32.eqz br_if $spec_calibration_spec_tcb_shape
 local.get $spec_receiver ref.cast (ref $Object) local.tee $spec_object struct.get $Object $value ref.is_null i32.eqz br_if $spec_calibration_spec_tcb_shape
 local.get $spec_object struct.get $PropertyMap $shape local.tee $spec_shape ref.is_null br_if $spec_calibration_spec_tcb_shape
 local.get $spec_shape struct.get $PropertyShape $attributes ref.is_null i32.eqz br_if $spec_calibration_spec_tcb_shape
local.get $spec_object struct.get $PropertyMap $size i32.const 0 i32.le_u br_if $spec_calibration_spec_tcb_shape
 local.get $spec_shape struct.get $PropertyShape $keys i32.const 0 array.get $I32Array i32.const 6316 i32.ne br_if $spec_calibration_spec_tcb_shape
local.get $spec_object struct.get $PropertyMap $size i32.const 1 i32.le_u br_if $spec_calibration_spec_tcb_shape
 local.get $spec_shape struct.get $PropertyShape $keys i32.const 1 array.get $I32Array i32.const 51476 i32.ne br_if $spec_calibration_spec_tcb_shape
local.get $spec_shape struct.get $PropertyShape $id i32.const 1 i32.add global.set $spec_tcb_shape end end
    local.get $this
    local.set $receiver-1
    local.get $this
    local.set $spec_receiver
 block $spec_done_431356 block $spec_miss_431356
 local.get $spec_receiver ref.test (ref $Object) i32.eqz br_if $spec_miss_431356
 local.get $spec_receiver ref.cast (ref $Object) local.tee $spec_object struct.get $Object $value ref.is_null i32.eqz br_if $spec_miss_431356
 local.get $spec_object struct.get $PropertyMap $shape local.tee $spec_shape ref.is_null br_if $spec_miss_431356
 local.get $spec_shape struct.get $PropertyShape $id i32.const 1 i32.add global.get $spec_scheduler_shape i32.ne br_if $spec_miss_431356
 local.get $spec_object struct.get $PropertyMap $values i32.const 3 array.get $PropertyValuesArray local.set $spec_value br $spec_done_431356 end local.get $spec_receiver i32.const 23816 i32.const 431356 call $fs_unit_read_at local.set $spec_value end
local.get $spec_value
    local.set $assigned-1
    local.get $receiver-1
    local.get $assigned-1 local.set $spec_value
local.set $spec_receiver
 block $spec_done_431388 block $spec_miss_431388
 local.get $spec_receiver ref.test (ref $Object) i32.eqz br_if $spec_miss_431388
 local.get $spec_receiver ref.cast (ref $Object) local.tee $spec_object struct.get $Object $value ref.is_null i32.eqz br_if $spec_miss_431388
 local.get $spec_object struct.get $PropertyMap $shape local.tee $spec_shape ref.is_null br_if $spec_miss_431388
 local.get $spec_shape struct.get $PropertyShape $id i32.const 1 i32.add global.get $spec_scheduler_shape i32.ne br_if $spec_miss_431388
 local.get $spec_object struct.get $PropertyMap $values i32.const 4 local.get $spec_value array.set $PropertyValuesArray br $spec_done_431388 end local.get $spec_receiver i32.const 419808 local.get $spec_value i32.const 431388 call $fs_unit_store_at end

    local.get $assigned-1
    drop
    i32.const 2063597567
    drop
    block $block-1IHCsgQ
      loop $block-1IHCsgQ_loop
        local.get $this

        local.set $spec_receiver
 block $spec_done_431420 block $spec_miss_431420
 local.get $spec_receiver ref.test (ref $Object) i32.eqz br_if $spec_miss_431420
 local.get $spec_receiver ref.cast (ref $Object) local.tee $spec_object struct.get $Object $value ref.is_null i32.eqz br_if $spec_miss_431420
 local.get $spec_object struct.get $PropertyMap $shape local.tee $spec_shape ref.is_null br_if $spec_miss_431420
 local.get $spec_shape struct.get $PropertyShape $id i32.const 1 i32.add global.get $spec_scheduler_shape i32.ne br_if $spec_miss_431420
 local.get $spec_object struct.get $PropertyMap $values i32.const 4 array.get $PropertyValuesArray local.set $spec_value br $spec_done_431420 end local.get $spec_receiver i32.const 419808 i32.const 431420 call $fs_unit_read_at local.set $spec_value end
local.get $spec_value

        call $fs_loose_nullish

        i32.eqz

        i32.eqz

        br_if $block-1IHCsgQ

        local.get $this

        local.set $spec_receiver
 block $spec_done_431452 block $spec_miss_431452
 local.get $spec_receiver ref.test (ref $Object) i32.eqz br_if $spec_miss_431452
 local.get $spec_receiver ref.cast (ref $Object) local.tee $spec_object struct.get $Object $value ref.is_null i32.eqz br_if $spec_miss_431452
 local.get $spec_object struct.get $PropertyMap $shape local.tee $spec_shape ref.is_null br_if $spec_miss_431452
 local.get $spec_shape struct.get $PropertyShape $id i32.const 1 i32.add global.get $spec_scheduler_shape i32.ne br_if $spec_miss_431452
 local.get $spec_object struct.get $PropertyMap $values i32.const 4 array.get $PropertyValuesArray local.set $spec_value br $spec_done_431452 end local.get $spec_receiver i32.const 419808 i32.const 431452 call $fs_unit_read_at local.set $spec_value end
local.get $spec_value

        local.tee $receiver-2

        i32.const 419936

        i32.const 431484

        call $fs_read_method_at

        local.set $callee-1

        local.get $callee-1

        i32.const 1486

        call $fs_local_method_target

        local.tee $fs_direct_callee

        ref.test nullref

        if $fs_control_308
          local.get $callee-1
          local.get $receiver-2
          call $fs_call_scalar0
          local.set $fs_direct_result
        else
          local.get $fs_direct_callee
          struct.get $Function $scope
          local.get $receiver-2
          ref.null any
          ref.null any
          ref.null any
          ref.null any
          i32.const 0
          ref.null any
          call $fs_scalar_body_function-361
          local.set $fs_direct_result
        end

        local.get $fs_direct_result

        i32.const 2046820457

        drop

        call $cast_ref_to_i32_bool

        if $fs_control_309
          local.get $this
          local.set $receiver-3
          local.get $this
          local.set $spec_receiver
 block $spec_done_431516 block $spec_miss_431516
 local.get $spec_receiver ref.test (ref $Object) i32.eqz br_if $spec_miss_431516
 local.get $spec_receiver ref.cast (ref $Object) local.tee $spec_object struct.get $Object $value ref.is_null i32.eqz br_if $spec_miss_431516
 local.get $spec_object struct.get $PropertyMap $shape local.tee $spec_shape ref.is_null br_if $spec_miss_431516
 local.get $spec_shape struct.get $PropertyShape $id i32.const 1 i32.add global.get $spec_scheduler_shape i32.ne br_if $spec_miss_431516
 local.get $spec_object struct.get $PropertyMap $values i32.const 4 array.get $PropertyValuesArray local.set $spec_value br $spec_done_431516 end local.get $spec_receiver i32.const 419808 i32.const 431516 call $fs_unit_read_at local.set $spec_value end
local.get $spec_value
          local.set $spec_receiver
 block $spec_done_431548 block $spec_miss_431548
 local.get $spec_receiver ref.test (ref $Object) i32.eqz br_if $spec_miss_431548
 local.get $spec_receiver ref.cast (ref $Object) local.tee $spec_object struct.get $Object $value ref.is_null i32.eqz br_if $spec_miss_431548
 local.get $spec_object struct.get $PropertyMap $shape local.tee $spec_shape ref.is_null br_if $spec_miss_431548
 local.get $spec_shape struct.get $PropertyShape $id i32.const 1 i32.add global.get $spec_tcb_shape i32.ne br_if $spec_miss_431548
 local.get $spec_object struct.get $PropertyMap $values i32.const 0 array.get $PropertyValuesArray local.set $spec_value br $spec_done_431548 end local.get $spec_receiver i32.const 6316 i32.const 431548 call $fs_unit_read_at local.set $spec_value end
local.get $spec_value
          local.set $assigned-2
          local.get $receiver-3
          local.get $assigned-2 local.set $spec_value
local.set $spec_receiver
 block $spec_done_431580 block $spec_miss_431580
 local.get $spec_receiver ref.test (ref $Object) i32.eqz br_if $spec_miss_431580
 local.get $spec_receiver ref.cast (ref $Object) local.tee $spec_object struct.get $Object $value ref.is_null i32.eqz br_if $spec_miss_431580
 local.get $spec_object struct.get $PropertyMap $shape local.tee $spec_shape ref.is_null br_if $spec_miss_431580
 local.get $spec_shape struct.get $PropertyShape $id i32.const 1 i32.add global.get $spec_scheduler_shape i32.ne br_if $spec_miss_431580
 local.get $spec_object struct.get $PropertyMap $values i32.const 4 local.get $spec_value array.set $PropertyValuesArray br $spec_done_431580 end local.get $spec_receiver i32.const 419808 local.get $spec_value i32.const 431580 call $fs_unit_store_at end

          local.get $assigned-2
          drop
          i32.const 2063597567
          drop
        else
          local.get $this
          local.set $receiver-4
          local.get $this
          local.set $spec_receiver
 block $spec_done_431612 block $spec_miss_431612
 local.get $spec_receiver ref.test (ref $Object) i32.eqz br_if $spec_miss_431612
 local.get $spec_receiver ref.cast (ref $Object) local.tee $spec_object struct.get $Object $value ref.is_null i32.eqz br_if $spec_miss_431612
 local.get $spec_object struct.get $PropertyMap $shape local.tee $spec_shape ref.is_null br_if $spec_miss_431612
 local.get $spec_shape struct.get $PropertyShape $id i32.const 1 i32.add global.get $spec_scheduler_shape i32.ne br_if $spec_miss_431612
 local.get $spec_object struct.get $PropertyMap $values i32.const 4 array.get $PropertyValuesArray local.set $spec_value br $spec_done_431612 end local.get $spec_receiver i32.const 419808 i32.const 431612 call $fs_unit_read_at local.set $spec_value end
local.get $spec_value
          local.set $spec_receiver
 block $spec_done_431644 block $spec_miss_431644
 local.get $spec_receiver ref.test (ref $Object) i32.eqz br_if $spec_miss_431644
 local.get $spec_receiver ref.cast (ref $Object) local.tee $spec_object struct.get $Object $value ref.is_null i32.eqz br_if $spec_miss_431644
 local.get $spec_object struct.get $PropertyMap $shape local.tee $spec_shape ref.is_null br_if $spec_miss_431644
 local.get $spec_shape struct.get $PropertyShape $id i32.const 1 i32.add global.get $spec_tcb_shape i32.ne br_if $spec_miss_431644
 local.get $spec_object struct.get $PropertyMap $values i32.const 1 array.get $PropertyValuesArray local.set $spec_value br $spec_done_431644 end local.get $spec_receiver i32.const 51476 i32.const 431644 call $fs_unit_read_at local.set $spec_value end
local.get $spec_value
          local.set $assigned-3
          local.get $receiver-4
          local.get $assigned-3 local.set $spec_value
local.set $spec_receiver
 block $spec_done_431676 block $spec_miss_431676
 local.get $spec_receiver ref.test (ref $Object) i32.eqz br_if $spec_miss_431676
 local.get $spec_receiver ref.cast (ref $Object) local.tee $spec_object struct.get $Object $value ref.is_null i32.eqz br_if $spec_miss_431676
 local.get $spec_object struct.get $PropertyMap $shape local.tee $spec_shape ref.is_null br_if $spec_miss_431676
 local.get $spec_shape struct.get $PropertyShape $id i32.const 1 i32.add global.get $spec_scheduler_shape i32.ne br_if $spec_miss_431676
 local.get $spec_object struct.get $PropertyMap $values i32.const 5 local.get $spec_value array.set $PropertyValuesArray br $spec_done_431676 end local.get $spec_receiver i32.const 419828 local.get $spec_value i32.const 431676 call $fs_unit_store_at end

          local.get $assigned-3
          drop
          i32.const 2063597567
          drop
          local.get $this
          local.set $receiver-5
          local.get $this
          local.set $spec_receiver
 block $spec_done_431708 block $spec_miss_431708
 local.get $spec_receiver ref.test (ref $Object) i32.eqz br_if $spec_miss_431708
 local.get $spec_receiver ref.cast (ref $Object) local.tee $spec_object struct.get $Object $value ref.is_null i32.eqz br_if $spec_miss_431708
 local.get $spec_object struct.get $PropertyMap $shape local.tee $spec_shape ref.is_null br_if $spec_miss_431708
 local.get $spec_shape struct.get $PropertyShape $id i32.const 1 i32.add global.get $spec_scheduler_shape i32.ne br_if $spec_miss_431708
 local.get $spec_object struct.get $PropertyMap $values i32.const 4 array.get $PropertyValuesArray local.set $spec_value br $spec_done_431708 end local.get $spec_receiver i32.const 419808 i32.const 431708 call $fs_unit_read_at local.set $spec_value end
local.get $spec_value
          local.tee $receiver-6
          i32.const 418312
          i32.const 431740
          call $fs_read_method_at
          local.set $callee-2
          local.get $callee-2
          local.get $receiver-6
          call $fs_call_scalar0
          i32.const 2046820622
          drop
          local.set $assigned-4
          local.get $receiver-5
          local.get $assigned-4 local.set $spec_value
local.set $spec_receiver
 block $spec_done_431772 block $spec_miss_431772
 local.get $spec_receiver ref.test (ref $Object) i32.eqz br_if $spec_miss_431772
 local.get $spec_receiver ref.cast (ref $Object) local.tee $spec_object struct.get $Object $value ref.is_null i32.eqz br_if $spec_miss_431772
 local.get $spec_object struct.get $PropertyMap $shape local.tee $spec_shape ref.is_null br_if $spec_miss_431772
 local.get $spec_shape struct.get $PropertyShape $id i32.const 1 i32.add global.get $spec_scheduler_shape i32.ne br_if $spec_miss_431772
 local.get $spec_object struct.get $PropertyMap $values i32.const 4 local.get $spec_value array.set $PropertyValuesArray br $spec_done_431772 end local.get $spec_receiver i32.const 419808 local.get $spec_value i32.const 431772 call $fs_unit_store_at end

          local.get $assigned-4
          drop
          i32.const 2063597567
          drop
        end

        i32.const 2063597567

        drop

        br $block-1IHCsgQ_loop

      end
    end
    i32.const 2063597567
    drop
    ref.null any
    local.get $fs_frame_budget
    call $fs_local_call_leave
    return
  )
