(function(){
  var root=document.documentElement;

  /* Theme toggle — daylight by default */
  var tb=document.getElementById('theme');
  function setTheme(t){
    root.setAttribute('data-theme',t);
    tb.setAttribute('aria-pressed',String(t==='dark'));
    tb.setAttribute('aria-label',t==='dark'?'Switch to light theme':'Switch to dark theme');
  }
  setTheme(root.getAttribute('data-theme')==='dark'?'dark':'light');
  tb.addEventListener('click',function(){
    var t=root.getAttribute('data-theme')==='dark'?'light':'dark';
    setTheme(t);
    try{localStorage.setItem('offscript-theme',t)}catch(e){}
  });

  /* Copy buttons */
  function legacyCopy(s){
    return new Promise(function(res,rej){
      var ta=document.createElement('textarea');
      ta.value=s;ta.setAttribute('readonly','');
      ta.style.cssText='position:fixed;top:0;left:0;width:1px;height:1px;opacity:0';
      document.body.appendChild(ta);ta.select();
      var ok=false;try{ok=document.execCommand('copy')}catch(e){}
      ta.remove();ok?res():rej();
    });
  }
  function copy(s){
    if(navigator.clipboard&&window.isSecureContext){
      return navigator.clipboard.writeText(s).catch(function(){return legacyCopy(s)});
    }
    return legacyCopy(s);
  }
  document.querySelectorAll('.copy').forEach(function(b){
    var timer;
    b.addEventListener('click',function(){
      var el=document.getElementById(b.getAttribute('data-target'));
      if(!el)return;
      var status=document.getElementById('copy-status');
      status.textContent='';
      copy(el.textContent).then(function(){
        b.textContent='Copied';b.classList.add('ok');
        status.textContent='Copied to clipboard.';
      },function(){
        /* Clipboard blocked. Keep the displayed text ready for manual copy. */
        var s=window.getSelection&&window.getSelection();
        if(s){var r=document.createRange();r.selectNodeContents(el);s.removeAllRanges();s.addRange(r)}
        b.textContent=s?'Selected':'Copy';
        status.textContent=s?'Text selected. Copy it with your keyboard.':'Select and copy this text manually.';
      }).then(function(){
        clearTimeout(timer);
        timer=setTimeout(function(){b.textContent='Copy';b.classList.remove('ok')},1600);
      });
    });
  });
})();
