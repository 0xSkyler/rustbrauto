(() => {
  if (window.top!==window) return;
  const send=(event)=>{try{window.ipc.postMessage(JSON.stringify(event));}catch(_){}};
  const target=e=>{ if(e.id&&!/pass|token|secret|code/i.test(e.id))return {type:'css',selector:'#'+CSS.escape(e.id)}; const label=e.getAttribute('aria-label');if(label)return {type:'label',text:label.slice(0,160)}; const name=e.name; if(name&&!/pass|token|secret|code/i.test(name))return {type:'css',selector:e.tagName.toLowerCase()+'[name='+JSON.stringify(name)+']'};const text=e.textContent?.trim(); if(text&&text.length<100)return {type:'text',text,exact:true};return null;};
  document.addEventListener('click',event=>{
    const e=event.target instanceof Element?event.target.closest('button,a,input,select,textarea,[role=button]'):null;
    if(!e)return;
    if(window.__rbaPicking){event.preventDefault();event.stopImmediatePropagation();window.__rbaPicking=false;const t=target(e);if(t)send({type:'pick',target:t});return;}
    if(!event.isTrusted)return;
    const t=target(e);if(t)send({type:'click',target:t});
  },true);
  document.addEventListener('change',event=>{
    if(!event.isTrusted)return;
    const e=event.target;if(!(e instanceof Element))return;const t=target(e);if(!t)return;
    // Values never cross the recording bridge; even unfamiliar fields require user input.
    send({type:'input',target:t,sensitive:true});
  },true);
})();
