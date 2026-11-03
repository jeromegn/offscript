//! Compact guest-only bookkeeping for the typed UI ABI. Host tokens remain i64.
pub(super) const TYPES: &str = r#"
(type $nui_handlers (array (mut (ref null $nui_cb_0))))
(type $nui_meta (struct (field $id i64) (field $parent (mut i64)) (field $child (mut i64)) (field $last (mut i64)) (field $next (mut i64)) (field $previous (mut i64)) (field $handlers (mut (ref null $nui_handlers))) (field $live (mut i32))))
(type $nui_registry (array (mut (ref null $nui_meta))))
(type $nui_frames (array (mut (ref null $nui_cb_1))))
(type $nui_subscription (struct (field $node i64) (field $kind i32) (field $callback (ref null $nui_cb_0))))
(type $nui_event (struct (field $target i64) (field $current (mut i64)) (field $kind i32) (field $prevented (mut i32)) (field $flags i32) (field $time f64) (field $x f64) (field $y f64) (field $a f64) (field $b f64) (field $pointer f64) (field $button f64) (field $buttons f64) (field $text anyref) (field $code anyref)))
(type $nui_rect (struct (field $x f64) (field $y f64) (field $width f64) (field $height f64)))
"#;
pub(super) const CODE: &str = r#"
(global $nui_registry (mut (ref null $nui_registry)) (ref.null $nui_registry))
(global $nui_count (mut i32) (i32.const 0))
(global $nui_frames (mut (ref null $nui_frames)) (ref.null $nui_frames))
(global $nui_spare_frames (mut (ref null $nui_frames)) (ref.null $nui_frames))
(global $nui_frame_count (mut i32) (i32.const 0))
(func $nui_hash (param $id i64) (result i32)
 local.get $id local.get $id i64.const 32 i64.shr_u i64.xor i32.wrap_i64 i32.const 8191 i32.and)
(func $nui_find (param $id i64) (result (ref null $nui_meta)) (local $slot i32)(local $n i32)(local $m (ref null $nui_meta))
 local.get $id i64.eqz if ref.null $nui_meta return end
 local.get $id call $nui_hash local.set $slot
 loop $probe
  global.get $nui_registry local.get $slot array.get $nui_registry local.tee $m ref.is_null if ref.null $nui_meta return end
  local.get $m struct.get $nui_meta $id local.get $id i64.eq if
   local.get $m struct.get $nui_meta $live if local.get $m return end ref.null $nui_meta return
  end
  local.get $n i32.const 1 i32.add local.tee $n i32.const 8192 i32.ge_u if ref.null $nui_meta return end
  local.get $slot i32.const 1 i32.add i32.const 8191 i32.and local.set $slot br $probe
 end ref.null $nui_meta)
(func $nui_need (param $id i64)(result (ref $nui_meta))(local $m (ref null $nui_meta))
 local.get $id call $nui_find local.tee $m ref.is_null if i32.const 1 call $br_check end local.get $m ref.as_non_null)
(func $nui_register (param $id i64)(result i64)(local $slot i32)(local $m (ref null $nui_meta))
 local.get $id i64.eqz if call $br_host_last_error call $br_check end
 global.get $nui_count i32.const 4096 i32.ge_u if i32.const 7 call $br_check end
 local.get $id call $nui_hash local.set $slot
 block $found loop $probe
  global.get $nui_registry local.get $slot array.get $nui_registry local.tee $m ref.is_null br_if $found
  local.get $m struct.get $nui_meta $live i32.eqz br_if $found
  local.get $slot i32.const 1 i32.add i32.const 8191 i32.and local.set $slot br $probe
 end end
 global.get $nui_registry local.get $slot local.get $id i64.const 0 i64.const 0 i64.const 0 i64.const 0 i64.const 0 ref.null $nui_handlers i32.const 1 struct.new $nui_meta array.set $nui_registry
 global.get $nui_count i32.const 1 i32.add global.set $nui_count local.get $id)
(func $nui_detach (param $id i64)(local $m (ref $nui_meta))(local $p (ref $nui_meta))(local $prev i64)(local $next i64)(local $parent i64)
 local.get $id call $nui_need local.set $m
 local.get $m struct.get $nui_meta $parent local.tee $parent i64.eqz if return end
 local.get $parent call $nui_need local.set $p
 local.get $m struct.get $nui_meta $previous local.set $prev local.get $m struct.get $nui_meta $next local.set $next
 local.get $prev i64.eqz if local.get $p local.get $next struct.set $nui_meta $child
 else local.get $prev call $nui_need local.get $next struct.set $nui_meta $next end
 local.get $next i64.eqz if local.get $p local.get $prev struct.set $nui_meta $last
 else local.get $next call $nui_need local.get $prev struct.set $nui_meta $previous end
 local.get $m i64.const 0 struct.set $nui_meta $parent local.get $m i64.const 0 struct.set $nui_meta $next local.get $m i64.const 0 struct.set $nui_meta $previous)
(func $nui_attach (param $parent i64)(param $child i64)(param $before i64)(local $p (ref $nui_meta))(local $c (ref $nui_meta))(local $prev i64)
 local.get $child local.get $before i64.eq if return end
 local.get $child call $nui_detach local.get $parent call $nui_need local.set $p local.get $child call $nui_need local.set $c
 local.get $before i64.eqz if local.get $p struct.get $nui_meta $last local.set $prev
 else local.get $before call $nui_need struct.get $nui_meta $previous local.set $prev end
 local.get $c local.get $parent struct.set $nui_meta $parent local.get $c local.get $before struct.set $nui_meta $next local.get $c local.get $prev struct.set $nui_meta $previous
 local.get $prev i64.eqz if local.get $p local.get $child struct.set $nui_meta $child
 else local.get $prev call $nui_need local.get $child struct.set $nui_meta $next end
 local.get $before i64.eqz if local.get $p local.get $child struct.set $nui_meta $last
 else local.get $before call $nui_need local.get $child struct.set $nui_meta $previous end)
(func $nui_clear_children (param $id i64)(local $m (ref $nui_meta))(local $child i64)
 local.get $id call $nui_need local.set $m
 block $done loop $children
  local.get $m struct.get $nui_meta $child local.tee $child i64.eqz br_if $done
  local.get $child call $nui_detach br $children
 end end)
(func $nui_forget (param $id i64)(local $m (ref $nui_meta))(local $child i64)(local $next i64)
 local.get $id call $nui_need local.set $m local.get $m struct.get $nui_meta $child local.set $child
 block $done loop $children
  local.get $child i64.eqz br_if $done
  local.get $child call $nui_need struct.get $nui_meta $next local.set $next
  local.get $child call $nui_forget local.get $next local.set $child br $children
 end end
 local.get $m i32.const 0 struct.set $nui_meta $live local.get $m ref.null $nui_handlers struct.set $nui_meta $handlers
 local.get $m i64.const 0 struct.set $nui_meta $parent local.get $m i64.const 0 struct.set $nui_meta $child local.get $m i64.const 0 struct.set $nui_meta $last local.get $m i64.const 0 struct.set $nui_meta $next local.get $m i64.const 0 struct.set $nui_meta $previous
 global.get $nui_count i32.const 1 i32.sub global.set $nui_count)
(func $nui_unsubscribe (type $nui_sig_2) (param $env anyref)(local $s (ref $nui_subscription))(local $m (ref null $nui_meta))(local $h (ref null $nui_handlers))
 local.get $env ref.cast (ref $nui_subscription) local.set $s
 local.get $s struct.get $nui_subscription $node call $nui_find local.tee $m ref.is_null if return end
 local.get $m struct.get $nui_meta $handlers local.tee $h ref.is_null if return end
 local.get $h local.get $s struct.get $nui_subscription $kind array.get $nui_handlers local.get $s struct.get $nui_subscription $callback ref.eq if
 local.get $h local.get $s struct.get $nui_subscription $kind ref.null $nui_cb_0 array.set $nui_handlers end)
(elem declare func $nui_unsubscribe)
(func $nui_on (param $node i64)(param $kind i32)(param $callback (ref null $nui_cb_0))(result (ref null $nui_cb_2))(local $m (ref $nui_meta))(local $h (ref null $nui_handlers))
 local.get $kind i32.eqz if i32.const 3 call $br_check end
 local.get $node call $nui_need local.set $m
 local.get $m struct.get $nui_meta $handlers local.tee $h ref.is_null if
  i32.const 13 array.new_default $nui_handlers local.set $h local.get $m local.get $h struct.set $nui_meta $handlers
 end
 local.get $h local.get $kind local.get $callback array.set $nui_handlers
 local.get $node local.get $kind local.get $callback struct.new $nui_subscription ref.func $nui_unsubscribe struct.new $nui_cb_2)
(func $nui_request_frame (param $callback (ref null $nui_cb_1))
 global.get $nui_frame_count i32.const 256 i32.ge_u if i32.const 7 call $br_check end
 global.get $nui_frames global.get $nui_frame_count local.get $callback array.set $nui_frames
 global.get $nui_frame_count i32.const 1 i32.add global.set $nui_frame_count
 call $br_host_request_animation_frame call $br_check)
(func $nui_frame (param $time f64)(local $queue (ref null $nui_frames))(local $count i32)(local $i i32)(local $cb (ref null $nui_cb_1))
 global.get $nui_frames local.set $queue global.get $nui_frame_count local.set $count
 global.get $nui_spare_frames global.set $nui_frames local.get $queue global.set $nui_spare_frames i32.const 0 global.set $nui_frame_count
 block $done loop $callbacks
  local.get $i local.get $count i32.ge_u br_if $done
  local.get $queue local.get $i array.get $nui_frames local.set $cb
  local.get $queue local.get $i ref.null $nui_cb_1 array.set $nui_frames
  local.get $cb struct.get $nui_cb_1 $env local.get $time local.get $cb struct.get $nui_cb_1 $code call_ref $nui_sig_1
  local.get $i i32.const 1 i32.add local.set $i br $callbacks
 end end)
(func $nui_handler (param $node i64)(param $kind i32)(result (ref null $nui_cb_0))(local $m (ref null $nui_meta))(local $h (ref null $nui_handlers))
 local.get $node call $nui_find local.tee $m ref.is_null if ref.null $nui_cb_0 return end
 local.get $m struct.get $nui_meta $handlers local.tee $h ref.is_null if ref.null $nui_cb_0 return end
 local.get $h local.get $kind array.get $nui_handlers)
(func $nui_bounds (param $node i64)(result (ref null $nui_rect))(local $s i32)
 local.get $node global.get $br_memory i32.const 196672 i32.add call $br_host_get_bounds local.tee $s i32.const -1 i32.eq if call $br_host_last_error call $br_check end
 local.get $s i32.eqz if ref.null $nui_rect return end
 global.get $br_memory i32.const 196672 i32.add f32.load f64.promote_f32
 global.get $br_memory i32.const 196676 i32.add f32.load f64.promote_f32
 global.get $br_memory i32.const 196680 i32.add f32.load f64.promote_f32
 global.get $br_memory i32.const 196684 i32.add f32.load f64.promote_f32 struct.new $nui_rect)
(func $nui_terminate
 ref.null $nui_registry global.set $nui_registry ref.null $nui_frames global.set $nui_frames ref.null $nui_frames global.set $nui_spare_frames i32.const 0 global.set $nui_frame_count)
"#;
