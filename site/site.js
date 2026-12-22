(function(){
  var root=document.documentElement;

  /* Follow system changes until the visitor chooses a theme. */
  var tb=document.getElementById('theme');
  var system=matchMedia('(prefers-color-scheme: dark)');
  var override;
  try{override=localStorage.getItem('offscript-theme')}catch(e){}
  function setTheme(t){
    if(t!=='dark'&&t!=='light')t=system.matches?'dark':'light';
    root.setAttribute('data-theme',t);
    tb.setAttribute('aria-pressed',String(t==='dark'));
    tb.setAttribute('aria-label',t==='dark'?'Switch to light theme':'Switch to dark theme');
    tb.title=tb.getAttribute('aria-label')+'. Shift-click to follow the system theme.';
  }
  setTheme(override);
  system.addEventListener('change',function(){setTheme(override)});
  window.addEventListener('storage',function(event){
    if(event.key==='offscript-theme'||event.key===null){
      override=event.newValue;
      setTheme(override);
    }
  });
  tb.addEventListener('click',function(event){
    override=event.shiftKey?null:root.getAttribute('data-theme')==='dark'?'light':'dark';
    setTheme(override);
    try{
      if(override)localStorage.setItem('offscript-theme',override);
      else localStorage.removeItem('offscript-theme');
    }catch(e){}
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
