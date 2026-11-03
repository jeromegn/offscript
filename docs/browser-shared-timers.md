# Browser timer lowering during shared runtime compilation

Browser bindings are JavaScript compiled into the shared Browser runtime. The
backend must receive the browser timer policy before lowering these sources.
Setting `legacy_timers` in the later runtime installer only affects subsequently
compiled page units; it cannot change calls already lowered inside the bindings.

In particular, XMLHttpRequest.send's timeout arm calls setTimeout. Lowering that
call as the CLI timer intrinsic bypassed the embedder's global timer binding and
entered the WASI subscribe-duration stub. A timed player request could therefore
trap during MediaSource source-open delivery and disable the page's JavaScript,
leaving its CSS loading spinner running. Browser runtime source lowering now
resolves that call through the page global. Script/HTTP runtimes retain their
existing intrinsic timer policy.

Bowser's regression `shared_xhr_timeout_uses_browser_timers_and_keeps_spa_navigation_alive`
exercises the actual shared bindings in eager and lazy modes. It schedules a
request timeout through the host timer bridge, delivers the timeout callback,
then uses history.pushState and a microtask to render new content after a click.
The test reproduced the subscribe_duration trap before the change.
