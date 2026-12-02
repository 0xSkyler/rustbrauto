function(arg) {
  try {
    if (arg.origin && location.origin !== arg.origin) return {error:'origin_changed'};
    const visible = e => e instanceof Element && e.getClientRects().length && getComputedStyle(e).visibility !== 'hidden';
    const sensitive = e => /password|one.time.code|cc-|credit|card|cvv|cvc|secret|token|otp|verification|auth|\bpin\b/i.test([e.type,e.name,e.id,e.autocomplete,e.getAttribute('aria-label')].join(' '));
    const nodes = [], roots=[document];
    for(let i=0;i<roots.length&&i<1024&&nodes.length<10000;i++) {
      for(const e of roots[i].querySelectorAll('*')) {if(nodes.length>=10000)break;nodes.push(e);if(e.shadowRoot&&roots.length<1024)roots.push(e.shadowRoot);}
    }
    const name = e => e.getAttribute('aria-label') || (e.getAttribute('aria-labelledby')||'').split(/\s+/).filter(Boolean).map(id=>e.getRootNode().getElementById?.(id)?.textContent?.trim()||'').join(' ') || e.labels?.[0]?.textContent?.trim() || e.getAttribute('alt') || e.textContent?.trim() || '';
    const role = e => e.getAttribute('role') || ({BUTTON:'button',A:'link',TEXTAREA:'textbox',SELECT:'combobox',IMG:'img'}[e.tagName]) || (e.tagName==='INPUT' ? ({checkbox:'checkbox',radio:'radio',submit:'button',button:'button'}[e.type] || 'textbox') : '');
    const locate = (target, depth=0) => {
      if (!target||depth>1) return [];
      let matches = [];
      if(target.type==='fallback') {for(const strategy of (target.strategies||[]).slice(0,8)) {matches=locate(strategy,depth+1);if(matches.length)return matches;}return [];}
      if (target.type==='css') {for(const root of roots) {matches.push(...Array.from(root.querySelectorAll(target.selector)).slice(0,10000-matches.length));if(matches.length>=10000)break;}}
      else if (target.type==='x_path' || target.type==='xpath') { const result=document.evaluate(target.expression,document,null,XPathResult.ORDERED_NODE_SNAPSHOT_TYPE,null); for(let i=0;i<Math.min(result.snapshotLength,10000);i++)matches.push(result.snapshotItem(i)); }
      else if (target.type==='role') matches=nodes.filter(e=>role(e)===target.role && name(e)===target.name);
      else if (target.type==='label') matches=nodes.filter(e=>(e.getAttribute('aria-label')===target.text)||(e.hasAttribute('aria-labelledby')&&name(e)===target.text)||(e.labels&&Array.from(e.labels).some(l=>l.textContent.trim()===target.text)));
      else if (target.type==='text') { matches=nodes.filter(e=>target.exact?e.textContent?.trim()===target.text:e.textContent?.includes(target.text)); matches=matches.filter(e=>!matches.some(other=>other!==e&&e.contains(other))); }
      const attached=arg.op==='wait'&&(arg.state==='attached'||arg.state==='absent');
      return matches.filter(e=>e instanceof Element&&(attached||visible(e)));
    };
    if (arg.op==='inspect') return {ok:true,value:nodes.filter(visible).slice(0,250).map(e=>({tag:e.tagName,role:role(e),name:sensitive(e)?'[protected]':name(e).slice(0,120),id:sensitive(e)?'':e.id})),truncated:nodes.length>=10000};
    if (arg.op==='text') return {ok:true,value:(document.body?.innerText||'').slice(0,65536)};
    if (arg.op==='scroll') { scrollBy({left:arg.x,top:arg.y,behavior:'instant'}); return {ok:true}; }
    if (arg.op==='ready') return {ok:document.readyState==='complete',url:location.href};
    if (arg.op==='mask') { for(const e of nodes) if(e.matches('input,textarea,select,[contenteditable=true]')) {e.dataset.rbaMask=JSON.stringify({value:e.style.getPropertyValue('visibility'),priority:e.style.getPropertyPriority('visibility')});e.style.setProperty('visibility','hidden','important');} return {ok:true}; }
    if (arg.op==='unmask') { for(const e of nodes) if(e.hasAttribute('data-rba-mask')) {const saved=JSON.parse(e.dataset.rbaMask);e.style.setProperty('visibility',saved.value,saved.priority);delete e.dataset.rbaMask;} return {ok:true}; }
    if (arg.op==='pick') { window.__rbaPicking=true; return {ok:true}; }
    if(nodes.some(e=>visible(e)&&e.matches('iframe[src*="recaptcha"][title*="challenge"],iframe[src*="hcaptcha"][title*="challenge"],iframe[src*="challenges.cloudflare.com"],[role="dialog"][aria-label*="CAPTCHA"],#challenge-running'))) return {error:'security_challenge'};
    const matches=locate(arg.target);
    if(arg.op==='wait') { const found=matches.length; return {ok:arg.state==='absent'||arg.state==='hidden'?found===0:found===1,count:found}; }
    if(arg.op==='exists') return {ok:true,predicate:matches.length===1};
    if(matches.length!==1) return {error:matches.length?'ambiguous_target':'target_missing',count:matches.length};
    const e=matches[0];
    if(arg.op==='extract'||arg.op==='assert'||arg.op==='contains') {
      if(sensitive(e)||e.matches('input,textarea,[contenteditable=true]')) return {error:'protected_observation'};
      const value=(e.textContent||'').trim().slice(0,65536);
      if(arg.op==='extract') return {ok:true,value};
      if(arg.op==='contains') return {ok:true,predicate:value.includes(arg.text)};
      return {ok:arg.exact?value===arg.text:value.includes(arg.text),error:'assertion_failed'};
    }
    e.scrollIntoView({block:'center',inline:'center',behavior:'instant'});
    if(e.disabled||e.readOnly) return {error:'element_disabled'};
    if(arg.op==='fill') {
      if(sensitive(e)&&!arg.protected) return {error:'secure_input_required'};
      e.focus();
      if(e.isContentEditable) { if(arg.protected)return {error:'secure_input_requires_form_control'};e.textContent=arg.value; }
      else { const proto=e.tagName==='TEXTAREA'?HTMLTextAreaElement.prototype:HTMLInputElement.prototype; const setter=Object.getOwnPropertyDescriptor(proto,'value')?.set; if(!setter)return {error:'unsupported_input'}; setter.call(e,arg.value); }
      e.dispatchEvent(new Event('input',{bubbles:true}));e.dispatchEvent(new Event('change',{bubbles:true}));return (e.isContentEditable?e.textContent:e.value)===arg.value?{ok:true}:{error:'input_rejected'};
    }
    if(arg.op==='select') { if(e.tagName!=='SELECT')return {error:'not_select'}; const option=Array.from(e.options).find(o=>o.value===arg.value||o.text===arg.value);if(!option||option.disabled)return {error:'option_missing'};const expected=option.value;e.value=expected;e.dispatchEvent(new Event('input',{bubbles:true}));e.dispatchEvent(new Event('change',{bubbles:true}));return e.value===expected?{ok:true}:{error:'selection_rejected'}; }
    if(arg.op==='check') { if(e.type!=='checkbox'&&e.type!=='radio')return {error:'not_checkbox'};if(e.checked!==arg.checked)e.click();return e.checked===arg.checked?{ok:true}:{error:'checkbox_rejected'}; }
    if(arg.op==='upload-object') {if(e.tagName!=='INPUT'||e.type!=='file')return {error:'not_file_input'};return e;}
    if(arg.op==='focus') {e.focus();return {ok:true};}
    const rect=e.getBoundingClientRect(),x=rect.x+rect.width/2,y=rect.y+rect.height/2;
    const top=e.getRootNode().elementFromPoint?.(x,y)||document.elementFromPoint(x,y);
    if(!top||!(e===top||e.contains(top)||top.contains(e)))return {error:'element_obscured'};
    return {ok:true,x,y,tag:e.tagName,role:role(e),sensitive:sensitive(e)};
  } catch (_) { return {error:'invalid_target_or_dom_operation'}; }
}