// Cheap per-program assertions and fingerprint. The complete own-property graph
// is audited separately without benchmarking; this does not eagerly materialize
// every unused function's prototype in the measured program.
var __ms_fixture_types=__FIXTURE_EXPECTED_TYPES__;
var __ms_fixture_lengths=__FIXTURE_EXPECTED_LENGTHS__;
var __ms_fixture_sig=[];
for(var __ms_fj=0;__ms_fj<__ms_fixture_names.length;__ms_fj++){
  var __ms_fn=__ms_fixture_names[__ms_fj],__ms_fv=globalThis[__ms_fn];
  var __ms_fd=Object.getOwnPropertyDescriptor(globalThis,__ms_fn);
  if(!__ms_fd||!('value' in __ms_fd)||!__ms_fd.writable||!__ms_fd.enumerable||__ms_fd.configurable)
    throw new Error('fixture descriptor '+__ms_fn);
  if(typeof __ms_fv!==__ms_fixture_types[__ms_fn])throw new Error('fixture type '+__ms_fn);
  if(typeof __ms_fv==='function'&&__ms_fv.length!==__ms_fixture_lengths[__ms_fn])throw new Error('fixture arity '+__ms_fn);
  __ms_fixture_sig.push(__ms_fn+':'+typeof __ms_fv+(typeof __ms_fv==='function'?':'+__ms_fv.length:''));
}
var __ms_fixture_checks=[
 ['navigator.userAgent',navigator.userAgent,'Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/130.0 Safari/537.36'],
 ['navigator.platform',navigator.platform,'Linux x86_64'],
 ['navigator.language',navigator.language,'en-US'],
 ['navigator.languages',navigator.languages.join(','),'en-US'],
 ['navigator.vendor',navigator.vendor,'Google Inc.'],
 ['navigator.cookieEnabled',navigator.cookieEnabled,true],['navigator.onLine',navigator.onLine,true],
 ['navigator.hardwareConcurrency',navigator.hardwareConcurrency,8],['navigator.maxTouchPoints',navigator.maxTouchPoints,0],
 ['navigator.userAgentData',typeof navigator.userAgentData,'undefined'],
 ['window identity',window===globalThis&&self===window&&top===window&&parent===window&&frames===window,true],
 ['navigator identity',window.navigator===navigator,true],['document identity',window.document===document&&document.location===location,true],
 ['storage identity',localStorage===sessionStorage&&localStorage===__fsStorage,true],
 ['location.href',location.href,'https://www.youtube.com/watch?v=x'],['location.host',location.host,'www.youtube.com'],
 ['document.domain',document.domain,'www.youtube.com'],['document.nodeType',document.nodeType,9],
 ['document.readyState',document.readyState,'complete'],['document.visibilityState',document.visibilityState,'visible'],
 ['document.hidden',document.hidden,false],['document.cookie',document.cookie,''],['document.referrer',document.referrer,''],
 ['dimensions',[innerWidth,innerHeight,devicePixelRatio,pageXOffset,pageYOffset,scrollX,scrollY].join(','),'1920,1080,1,0,0,0,0'],
 ['screen',[screen.width,screen.height,screen.availWidth,screen.availHeight,screen.colorDepth].join(','),'1920,1080,1920,1080,24'],
 ['history.length',history.length,1],['storage.length',localStorage.length,0],
 ['performance.timeOrigin',performance.timeOrigin,0],['performance.navigationStart',performance.timing.navigationStart,0],
 ['document.timeline',document.timeline.currentTime,0],['NodeFilter.SHOW_ALL',NodeFilter.SHOW_ALL,-1],
 ['prototype aliases',HTMLElement.prototype===__Node.prototype&&Element===HTMLElement&&Node===__Node&&ResizeObserver.prototype===IntersectionObserver.prototype,true]
];
var __ms_fixture_values=[];
for(var __ms_fc=0;__ms_fc<__ms_fixture_checks.length;__ms_fc++){
  var __ms_ft=__ms_fixture_checks[__ms_fc];
  if(__ms_ft[1]!==__ms_ft[2])throw new Error('fixture value '+__ms_ft[0]);
  __ms_fixture_values.push([__ms_ft[0],__ms_ft[1]]);
}
var __ms_fixture_fingerprint=JSON.stringify({schema:3,globals:__ms_fixture_sig,values:__ms_fixture_values});
print('FIXTURE '+__ms_fixture_fingerprint);
