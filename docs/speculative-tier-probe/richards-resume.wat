  (func $spec_schedule_resume
    (param $parentScope (ref  $Scope))
    (param $this anyref)
    (param $resume i32)
    (param $incoming_budget i32)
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

    local.get $incoming_budget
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
    local.get $resume
    i32.eqz
    if
    local.get $this
    local.set $receiver-1
    local.get $this
    i32.const 23816
    i32.const 431356
    call $fs_unit_read_at
    local.set $assigned-1
    local.get $receiver-1
    i32.const 419808
    local.get $assigned-1
    i32.const 431388
    call $fs_unit_store_at
    local.get $assigned-1
    drop
    i32.const 2063597567
    drop
    end
    block $block-1IHCsgQ
      loop $block-1IHCsgQ_loop
        local.get $this

        i32.const 419808

        i32.const 431420

        call $fs_unit_read_at

        call $fs_loose_nullish

        i32.eqz

        i32.eqz

        br_if $block-1IHCsgQ

        local.get $this

        i32.const 419808

        i32.const 431452

        call $fs_unit_read_at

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
          i32.const 419808
          i32.const 431516
          call $fs_unit_read_at
          i32.const 6316
          i32.const 431548
          call $fs_unit_read_at
          local.set $assigned-2
          local.get $receiver-3
          i32.const 419808
          local.get $assigned-2
          i32.const 431580
          call $fs_unit_store_at
          local.get $assigned-2
          drop
          i32.const 2063597567
          drop
        else
          local.get $this
          local.set $receiver-4
          local.get $this
          i32.const 419808
          i32.const 431612
          call $fs_unit_read_at
          i32.const 51476
          i32.const 431644
          call $fs_unit_read_at
          local.set $assigned-3
          local.get $receiver-4
          i32.const 419828
          local.get $assigned-3
          i32.const 431676
          call $fs_unit_store_at
          local.get $assigned-3
          drop
          i32.const 2063597567
          drop
          local.get $this
          local.set $receiver-5
          local.get $this
          i32.const 419808
          i32.const 431708
          call $fs_unit_read_at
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
          i32.const 419808
          local.get $assigned-4
          i32.const 431772
          call $fs_unit_store_at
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
