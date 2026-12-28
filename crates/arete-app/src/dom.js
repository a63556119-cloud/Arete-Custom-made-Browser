// QuickJS bindings for one web document. Only the Rust host applies mutations.
(() => {
    const [rows, initialTitle, href, origin, saved, viewport=[1024,768,1]] = JSON.parse(__initial);
    delete globalThis.__initial;
    let ops = [], title = initialTitle, titleDirty = false, storageDirty = false, prevented = false;
    let requests = [], serial = 0, nextNode = 1000000, fetches = 0;
    const timers = new Map(), pending = new Map(), nodes = new Map();
    // Bounded, per-document observation. Delivery happens at the JS microtask checkpoint.
    const observers = new Set();
    class MutationObserver {
        constructor(callback) {
            if (typeof callback !== "function") throw new TypeError("Expected a callback");
            this.callback=callback; this.targets=new Map(); this.records=[]; this.scheduled=false;
        }
        observe(node,options={}) {
            if (!(node instanceof Target)) throw new TypeError("Expected a node");
            const attributes=options.attributes ?? (options.attributeFilter!=null || options.attributeOldValue!=null);
            const characterData=options.characterData ?? (options.characterDataOldValue!=null);
            if (!attributes && !characterData && !options.childList) throw new TypeError("Missing observation type");
            if ((!observers.has(this) && observers.size>=128) || (!this.targets.has(node) && this.targets.size>=128)) throw new RangeError("Observation limit");
            this.targets.set(node,{...options,attributes,characterData});
            observers.add(this);
        }
        disconnect(){observers.delete(this);this.targets.clear();this.records=[];}
        takeRecords(){return this.records.splice(0);}
    }
    function mutation(target,type,attributeName=null,oldValue=null,addedNodes=[],removedNodes=[]) {
        for(const obs of observers){
            if(obs.records.length>=512)continue;
            for(let n=target;n;n=n.parentNode){
                const o=obs.targets.get(n);
                if(!o?.[type] || (n!==target && !o.subtree))continue;
                if(type==="attributes" && o.attributeFilter && !o.attributeFilter.includes(attributeName))continue;
                const keep=type==="attributes"?o.attributeOldValue:o.characterDataOldValue;
                obs.records.push({target,type,attributeName,oldValue:keep?oldValue:null,addedNodes,removedNodes});
                if(!obs.scheduled){
                    obs.scheduled=true;
                    Promise.resolve().then(()=>{
                        obs.scheduled=false;
                        const batch=obs.takeRecords();
                        if(batch.length)obs.callback(batch,obs);
                    });
                }
                break;
            }
        }
    }
    const parseFragment=globalThis.__parseFragment;
    delete globalThis.__parseFragment;
    const escapeMarkup=value=>String(value).replace(/&/g,"&amp;").replace(/</g,"&lt;").replace(/>/g,"&gt;");
    function serializeNode(node){
        if(node.nodeType===3)return escapeMarkup(node.data);
        const tag=node.tagName.toLowerCase();
        let output="<"+tag;
        for(const [name,value] of node.attrs){
            if(!/^[a-zA-Z_:][a-zA-Z0-9_.:-]*$/.test(name))continue;
            output+=' '+name+'="'+escapeMarkup(value).replace(/"/g,"&quot;")+'"';
        }
        output+=">";
        if(/^(area|base|br|col|embed|hr|img|input|link|meta|param|source|track|wbr)$/.test(tag))return output;
        return output+node.innerHTML+"</"+tag+">";
    }
    function fragmentNodes(value){
        const source=value==null?"":String(value);
        if(source.length>32768)throw new RangeError("Fragment too large");
        const flat=JSON.parse(parseFragment(source));
        if(!flat||nextNode+flat.length>1002048)throw new RangeError("Fragment node limit");
        // Reserve enough mutations before replacing any live children.
        let cost=ops.length+1;
        for(const [,tag,attrs] of flat)cost+=tag===null?3:2+attrs.length;
        if(cost>512)throw new RangeError("Mutation limit");
        const roots=[],created=[];
        for(const [parent,tag,attrs,text] of flat){
            const node=tag===null?document.createTextNode(text):document.createElement(tag);
            for(const [key,v] of attrs)node.setAttribute(key,v);
            if(parent===null)roots.push(node);
            else created[parent].appendChild(node);
            created.push(node);
        }
        return roots;
    }
    class Target {
        get children(){return this._nodes.filter(c=>c instanceof Element);}
        get childNodes(){return this._nodes;}
        get nextSibling(){const p=this.parentNode;return p? p._nodes[p._nodes.indexOf(this)+1]??null:null;}
        get previousSibling(){const p=this.parentNode;return p? p._nodes[p._nodes.indexOf(this)-1]??null:null;}
        listeners = new Map();
        addEventListener(type, fn) {
            if (!this.listeners.has(type)) this.listeners.set(type, new Set());
            this.listeners.get(type).add(fn);
        }
        removeEventListener(type, fn) { this.listeners.get(type)?.delete(fn); }
        emit(type, e = {type, target:this, defaultPrevented:false, preventDefault(){this.defaultPrevented=true;},stopPropagation(){this.cancelBubble=true;}}) {
            e.currentTarget=this;
            for (const cb of this.listeners.get(type) || []) {
                try { cb.call(this,e); } catch {}
            }
            const inline = this.getAttribute?.("on" + type);
            try {
                if (inline && new Function("event", inline).call(this,e) === false) e.preventDefault();
                if (this["on"+type]?.call(this,e) === false) e.preventDefault();
            } catch {}
            if (this.parentNode && type !== "load" && !e.cancelBubble) this.parentNode.emit(type,e);
            return !e.defaultPrevented;
        }
        querySelectorAll(s) {
            const result=[];
            for(const child of this._nodes){
                if (child.matches?.(s)) result.push(child);
                result.push(...child.querySelectorAll(s));
            }
            return result;
        }
        querySelector(s) {
            for(const child of this._nodes){
                if(child.matches?.(s)) return child;
                const found=child.querySelector(s);
                if(found) return found;
            }
            return null;
        }
    }
    class Text extends Target {
        constructor(n, data) { super(); this.n=n; this._data=String(data); this.parentNode=null; this._nodes=[]; }
        get nodeType(){return 3;}
        cloneNode(){return document.createTextNode(this.data);}
        remove(){this.parentNode?.removeChild(this);}
        get textContent(){return this.data;}
        set textContent(v){this.data=String(v);}
        get data(){return this._data;}
        set data(v){const old=this._data;this._data=String(v);ops.push([this.n,"text",this.data]);mutation(this,"characterData",null,old);}
        get nodeName(){return "#text";}
        get nodeValue(){return this.data;}
        set nodeValue(v){this.data=v;}
        attach(){ ops.push([this.parentNode.n,"append",String(this.n)]); }
    }
    class Element extends Target {
        constructor(n, parent, tag, attrs, text) {
            super();
            this.n = n;
            this.parentNode = nodes.get(parent);
            this._nodes = [];
            this.parentNode?._nodes.push(this);
            this.tagName = tag.toUpperCase();
            this.attrs = new Map(attrs);
            this.text = "";
            if(this.tagName==="TEXTAREA") this.attrs.set("value",text);
            this.dataset = new Proxy({}, {
                get:(o,k)=>this.getAttribute("data-"+String(k).replace(/[A-Z]/g,c=>"-"+c.toLowerCase())) ?? undefined,
                set:(o,k,v)=>{this.setAttribute("data-"+String(k).replace(/[A-Z]/g,c=>"-"+c.toLowerCase()),v);return true;},
                deleteProperty:(o,k)=>{this.removeAttribute("data-"+String(k).replace(/[A-Z]/g,c=>"-"+c.toLowerCase()));return true;}
            });
            const tokens=()=>new Set(this.className.split(/\s+/).filter(Boolean));
            this.classList={
                contains:k=>tokens().has(k),
                add:(...keys)=>{const s=tokens();keys.forEach(k=>s.add(k));this.className=[...s].join(" ");},
                remove:(...keys)=>{const s=tokens();keys.forEach(k=>s.delete(k));this.className=[...s].join(" ");},
                toggle:(k,force)=>{const on=force??!tokens().has(k);this.classList[on?"add":"remove"](k);return !!on;}
            };
            this.style = new Proxy({}, {set:(o,k,v) => {
                o[k] = v;
                this.setAttribute("style", (this.getAttribute("style") || "") + ";" +
                    k.replace(/[A-Z]/g,c=>"-"+c.toLowerCase()) + ":" + v);
                return true;
            }});
        }
        appendChild(child) {
            if (!(child instanceof Element || child instanceof Text) || child===this) throw new TypeError("Expected a node");
            for (let p=this;p;p=p.parentNode) if(p===child) throw new TypeError("Cycle");
            if(child.parentNode){
                const old=child.parentNode;
                old._nodes=old._nodes.filter(c=>c!==child);
                mutation(old,"childList",null,null,[],[child]);
            }
            child.parentNode=this;
            this._nodes.push(child);
            if(this.isConnected) child.attach();
            mutation(this,"childList",null,null,[child]);
            return child;
        }
        insertBefore(child, ref) {
            if (!(child instanceof Element || child instanceof Text) || child===this) throw new TypeError("Expected a node");
            if (!ref) return this.appendChild(child);
            if(child===ref)return child;
            if (ref.parentNode!==this) throw new TypeError("Reference is not a child");
            for (let p=this;p;p=p.parentNode) if(p===child) throw new TypeError("Cycle");
            if(child.parentNode){
                const old=child.parentNode;
                old._nodes=old._nodes.filter(c=>c!==child);
                mutation(old,"childList",null,null,[],[child]);
            }
            child.parentNode=this;
            this._nodes.splice(this._nodes.indexOf(ref),0,child);
            mutation(this,"childList",null,null,[child]);
            if(this.isConnected){
                ops.push([this.n,"insert",String(child.n)+","+String(ref.n)]);
                for(const nested of child._nodes)nested.attach();
            }
            return child;
        }
        removeChild(child) {
            if (child?.parentNode!==this) throw new TypeError("Not a child");
            this._nodes=this._nodes.filter(c=>c!==child);
            child.parentNode=null;
            mutation(this,"childList",null,null,[],[child]);
            ops.push([this.n,"remove",String(child.n)]);
            return child;
        }
        replaceChild(fresh, old) {
            this.insertBefore(fresh, old);
            return this.removeChild(old);
        }
        get nodeType(){return 1;}
        get nodeName(){return this.tagName;}
        get parentElement(){return this.parentNode instanceof Element ? this.parentNode : null;}
        get firstElementChild(){return this._nodes.find(c=>c instanceof Element) ?? null;}
        get childElementCount(){return this._nodes.filter(c=>c instanceof Element).length;}
        contains(child){for(let n=child;n;n=n.parentNode) if(n===this)return true; return false;}
        closest(selector){for(let n=this;n;n=n.parentElement) if(n.matches(selector)) return n; return null;}
        append(...items){for(const item of items) this.appendChild(item instanceof Target ? item : document.createTextNode(item));}
        get firstChild(){return this._nodes[0] ?? null;}
        get lastChild(){return this._nodes[this._nodes.length-1] ?? null;}
        get childNodes(){return this._nodes;}
        get nextSibling(){const p=this.parentNode;if(!p)return null;const i=p._nodes.indexOf(this);return p._nodes[i+1] ?? null;}
        get previousSibling(){const p=this.parentNode;if(!p)return null;const i=p._nodes.indexOf(this);return p._nodes[i-1] ?? null;}
        getElementsByTagName(tag) {
            const t=String(tag).toUpperCase();
            return this.querySelectorAll("*").filter(e=>e instanceof Element && (t==="*" || e.tagName===t));
        }
        getElementsByClassName(names) {
            const keys=String(names).split(/\s+/).filter(Boolean);
            return this.querySelectorAll("*").filter(e=>e instanceof Element && keys.every(k=>e.classList.contains(k)));
        }
        cloneNode(deep=false) {
            const copy=document.createElement(this.tagName.toLowerCase());
            for (const [k,v] of this.attrs) copy.setAttribute(k,v);
            if (deep && this.text) copy.textContent=this.text;
            if (deep) for (const c of this._nodes) copy.appendChild(c.cloneNode(true));
            return copy;
        }
        get isConnected() {
            return this.parentNode===document || !!this.parentNode?.isConnected;
        }
        attach() {
            ops.push([this.parentNode.n,"append",String(this.n)]);
            for (const child of this._nodes) child.attach();
        }
        remove(){this.parentNode?.removeChild?.(this);}
        matches(selector) {
            // Bounded subset: tags, IDs, classes, attribute presence/equality
            // and descendants. Unsupported syntax must never match by accident.
            const simple=(node,part)=>{
                const tag=/^(\*|[\w-]+)/.exec(part);
                if(tag && tag[1]!=="*" && node.tagName!==tag[1].toUpperCase()) return false;
                let rest=part.slice(tag?.[0].length||0);
                while(rest){
                    const m=/^([.#])([\w-]+)|^\[([\w-]+)(?:=(?:"([^"]*)"|'([^']*)'|([\w-]+)))?\]/.exec(rest);
                    if(!m)return false;
                    if(m[1]==="#" && node.id!==m[2]) return false;
                    if(m[1]==="." && !node.classList.contains(m[2])) return false;
                    if(m[3]){
                        const value=m[4]??m[5]??m[6];
                        if(!node.hasAttribute(m[3]) || (value!==undefined && node.getAttribute(m[3])!==value))return false;
                    }
                    rest=rest.slice(m[0].length);
                }
                return !!part;
            };
            return String(selector).split(",").some(group=>{
                const chain=group.trim().replace(/\s*>\s*/g," > ").split(/\s+/);
                let el=this;
                if(!simple(el,chain.pop()))return false;
                while(chain.length){
                    const direct=chain.at(-1)===">";
                    if(direct)chain.pop();
                    const part=chain.pop();
                    if(!part)return false;
                    el=el.parentElement;
                    if(direct){
                        if(!el||!simple(el,part))return false;
                        continue;
                    }
                    while(el && !simple(el,part)) el=el.parentElement;
                    if(!el)return false;
                }
                return true;
            });
        }
        get textContent() { return this.text + this._nodes.map(c=>c.textContent).join(""); }
        set textContent(v) {
            const removed=this._nodes;
            for(const c of removed)c.parentNode=null;
            this._nodes=[];
            this.text="";
            const value=v==null?"":String(v);
            ops.push([this.n,"text",value]);
            if(value){
                const child=new Text(nextNode++,value);
                child.parentNode=this;
                this._nodes.push(child);
                nodes.set(child.n,child);
                ops.push([this.n,"bindtext",String(child.n)]);
            }
            if(removed.length||this._nodes.length)mutation(this,"childList",null,null,this._nodes.slice(),removed);
        }
        get innerHTML(){return this._nodes.map(serializeNode).join("");}
        set innerHTML(html){
            const items=fragmentNodes(html);
            this.textContent="";
            for(const item of items)this.appendChild(item);
        }
        get outerHTML(){return serializeNode(this);}
        set outerHTML(html){
            const parent=this.parentElement;
            if(!parent)return;
            for(const item of fragmentNodes(html))parent.insertBefore(item,this);
            parent.removeChild(this);
        }
        insertAdjacentHTML(position,html){
            const mode=String(position).toLowerCase();
            let parent,ref;
            switch(mode){
                case "beforebegin":parent=this.parentElement;ref=this;break;
                case "afterbegin":parent=this;ref=this.firstChild;break;
                case "beforeend":parent=this;ref=null;break;
                case "afterend":parent=this.parentElement;ref=this.nextSibling;break;
                default:throw new SyntaxError("Invalid position");
            }
            if(!parent)throw new TypeError("Element has no parent");
            for(const item of fragmentNodes(html))parent.insertBefore(item,ref);
        }
        get lastElementChild(){return this.children.at(-1)??null;}
        get nextElementSibling(){let el=this.nextSibling;while(el&&el.nodeType!==1)el=el.nextSibling;return el;}
        get previousElementSibling(){let el=this.previousSibling;while(el&&el.nodeType!==1)el=el.previousSibling;return el;}
        get ownerDocument(){return document;}
        get localName(){return this.tagName.toLowerCase();}
        get innerText() {return this.textContent;}
        set innerText(v) {this.textContent=v;}
        getAttribute(k) { return this.attrs.get(String(k).toLowerCase()) ?? null; }
        hasAttribute(k) { return this.attrs.has(String(k).toLowerCase()); }
        setAttribute(k,v) {
            k=String(k).toLowerCase();
            if (["checked","hidden","disabled"].includes(k)){this[k]=true;return;}
            mutation(this,"attributes",k,this.getAttribute(k));
            this.attrs.set(k,String(v)); ops.push([this.n,k,String(v)]);
        }
        removeAttribute(k) {
            k=String(k).toLowerCase();
            if (["checked","hidden","disabled"].includes(k)) this[k]=false;
            else if(this.attrs.has(k)){mutation(this,"attributes",k,this.getAttribute(k));this.attrs.delete(k);ops.push([this.n,"removeattr",k]);}
        }
        click() {this.emit("click");}
    }
    for (const [prop,attr] of Object.entries({id:"id",className:"class",value:"value",href:"href",title:"title"})) {
        Object.defineProperty(Element.prototype, prop, {get(){return this.getAttribute(attr) || "";},set(v){this.setAttribute(attr,v);}});
    }
    for (const k of ["hidden","checked","disabled"]) {
        Object.defineProperty(Element.prototype,k,{get(){return this.attrs.has(k);},set(v){
            if(v||this.attrs.has(k))mutation(this,"attributes",k,this.getAttribute(k));
            if (v) this.attrs.set(k,""); else this.attrs.delete(k);
            ops.push([this.n,k,String(!!v)]);
        }});
    }
    class XMLHttpRequest extends Target {
        constructor(){super();this._nodes=[];this.readyState=0;this.status=0;this.responseText="";this.response="";this.onload=null;this.onreadystatechange=null;}
        open(method,url){
            if(String(method).toUpperCase()!=="GET") throw new Error("Only GET is supported");
            this._url=String(url);
            this._change(1);
        }
        send(){
            if(this.readyState!==1) throw new Error("Call open first");
            const id=++serial;
            pending.set(id,{
                resolve:r=>r.text().then(t=>{
                    this.status=r.status;this.responseText=this.response=t;
                    this._change(4);
                    try{this.onload?.({type:"load",target:this});}catch{}
                }),
                reject:()=>{this.status=0;this._change(4);}
            });
            requests.push([id,this._url]);
        }
        _change(n){this.readyState=n;try{this.onreadystatechange?.({type:"readystatechange",target:this});}catch{}}
    }
    const document = new Target();
    document._nodes=[];
    nodes.set(0,document);
    for(const row of rows){
        if(row[2]!==null){nodes.set(row[0],new Element(...row));continue;}
        const child=new Text(row[0],row[4]);
        child.parentNode=nodes.get(row[1]);
        child.parentNode?._nodes.push(child);
        nodes.set(row[0],child);
    }
    document.createElement=tag=>{
        const n=nextNode++;
        const el=new Element(n,null,String(tag),[],"");
        nodes.set(n,el);
        ops.push([n,"create",el.tagName.toLowerCase()]);
        return el;
    };
    document.createTextNode=data=>{
        const n=nextNode++;
        const el=new Text(n,data);
        nodes.set(n,el);
        ops.push([n,"create","text"]);
        ops.push([n,"text",el.data]);
        return el;
    };
    document.getElementById = id=>document.querySelectorAll("*").find(el=>el.id===String(id) && el.hasAttribute("id")) ?? null;
    document.getElementsByTagName=Element.prototype.getElementsByTagName;
    document.getElementsByClassName=Element.prototype.getElementsByClassName;
    document.body = document.querySelector("body");
    document.head = document.querySelector("head");
    document.documentElement = document.querySelector("html");
    let readyState="loading";
    Object.defineProperty(document,"readyState",{get:()=>readyState});
    Object.defineProperty(document,"title",{get:()=>title,set:v=>{title=String(v); titleDirty=true;}});
    const globals = new Target();
    const testMedia=globalThis.__mediaTest;
    delete globalThis.__mediaTest;
    let [width,height,dpr]=viewport;
    const queries=new Set();
    function matchMedia(input){
        const media=String(input);
        const q=new Target();
        const matches=()=>media.length<=2048 && testMedia(media,width,height);
        Object.defineProperties(q,{media:{value:media},matches:{get:matches}});
        q.addListener=fn=>q.addEventListener("change",fn);
        q.removeListener=fn=>q.removeEventListener("change",fn);
        if(queries.size<128) queries.add({q,last:q.matches});
        return q;
    }
    Object.defineProperties(globalThis,{
        innerWidth:{get:()=>Math.round(width)},innerHeight:{get:()=>Math.round(height)},
        devicePixelRatio:{get:()=>dpr}
    });
    if(document.documentElement)Object.defineProperties(document.documentElement,{
        clientWidth:{get:()=>Math.round(width)},clientHeight:{get:()=>Math.round(height)}
    });
    function resize(w,h,ratio){
        if(w===width && h===height && ratio===dpr)return;
        width=w;height=h;dpr=ratio;
        for(const item of [...queries]){
            const {q,last}=item;
            if(last===q.matches) continue;
            item.last=q.matches;
            q.emit("change",{type:"change",target:q,media:q.media,matches:item.last});
        }
        globals.emit("resize");
        try{globalThis.onresize?.()}catch{}
    }
    function storage(initial, persistent) {
        const map = new Map(Object.entries(initial));
        const changed = ()=>{if (persistent) storageDirty = true;};
        return {get length(){return map.size;},getItem:k=>map.get(String(k))??null,
            setItem(k,v){map.set(String(k),String(v));changed();},
            removeItem(k){map.delete(String(k));changed();}, clear(){map.clear();changed();},
            dump:()=>Object.fromEntries(map)};
    }
    const resolveWebURL=globalThis.__resolveWebURL;
    delete globalThis.__resolveWebURL;
    function decodePart(s){
        s=s.replace(/\+/g," ");
        try{return decodeURIComponent(s)}catch{return s}
    }
    const encodePart=s=>encodeURIComponent(s).replace(/%20/g,"+").replace(/[!'()~]/g,c=>"%"+c.charCodeAt(0).toString(16).toUpperCase());
    class URLSearchParams {
        constructor(init=""){
            this.pairs=[];
            if(typeof init==="string"){
                for(const part of init.replace(/^\?/,"").split("&")){
                    if(!part)continue;
                    const i=part.indexOf("=");
                    this.append(decodePart(i<0?part:part.slice(0,i)),i<0?"":decodePart(part.slice(i+1)));
                }
            }else if(init!=null){
                for(const pair of init[Symbol.iterator]?init:Object.entries(init)){
                    const parts=Array.from(pair);
                    if(parts.length!==2)throw new TypeError("Expected a name and value");
                    this.append(...parts);
                }
            }
        }
        get size(){return this.pairs.length}
        get(k){return this.pairs.find(p=>p[0]===String(k))?.[1]??null}
        getAll(k){return this.pairs.filter(p=>p[0]===String(k)).map(p=>p[1])}
        has(k,v){return this.pairs.some(p=>p[0]===String(k)&&(v===undefined||p[1]===String(v)))}
        append(k,v){this.pairs.push([String(k),String(v)]);this.changed?.()}
        delete(k,v){this.pairs=this.pairs.filter(p=>p[0]!==String(k)||(v!==undefined&&p[1]!==String(v)));this.changed?.()}
        set(k,v){
            k=String(k);v=String(v);
            let seen=false;
            this.pairs=this.pairs.filter(p=>{
                if(p[0]!==k)return true;
                if(seen)return false;
                p[1]=v;seen=true;return true;
            });
            if(!seen)this.pairs.push([k,v]);
            this.changed?.();
        }
        sort(){this.pairs.sort(([a],[b])=>a<b?-1:a>b?1:0);this.changed?.()}
        *entries(){for(const [a,b] of this.pairs)yield [a,b]}
        *keys(){for(const [a] of this.pairs)yield a}
        *values(){for(const [,b] of this.pairs)yield b}
        [Symbol.iterator](){return this.entries()}
        forEach(fn,ctx){for(const [a,b] of this.pairs)fn.call(ctx,b,a,this)}
        toString(){return this.pairs.map(([a,b])=>encodePart(a)+"="+encodePart(b)).join("&")}
    }
    class URL {
        constructor(input,base){
            const raw=resolveWebURL(String(input),base===undefined?"":String(base));
            if(!raw)throw new TypeError("Invalid URL");
            Object.assign(this,JSON.parse(raw));
            this.searchParams=new URLSearchParams(this.search);
            this.searchParams.changed=()=>{
                const q=this.searchParams.toString();
                this.search=q?"?"+q:"";
                this.href=this.href.split(/[?#]/)[0]+this.search+this.hash;
            };
        }
        toString(){return this.href}
        toJSON(){return this.href}
    }
    const currentURL=new URL(href);
    document.location=currentURL;
    document.URL=document.documentURI=document.baseURI=href;
    const started=Date.now();
    Object.assign(globalThis, {
        window:globalThis, self:globalThis, matchMedia, document, location:currentURL,URL,URLSearchParams,performance:{timeOrigin:started,now:()=>Date.now()-started},Element,Text,MutationObserver,XMLHttpRequest,
        queueMicrotask: fn => Promise.resolve().then(fn),
        requestAnimationFrame(fn) { return setTimeout(()=>fn(performance.now()),16); },
        cancelAnimationFrame:id=>clearTimeout(id),
        localStorage:storage(saved,true),sessionStorage:storage({},false),
        addEventListener:globals.addEventListener.bind(globals),
        removeEventListener:globals.removeEventListener.bind(globals),
        setTimeout(fn,ms=0,...args) {
            if (typeof fn !== "function" || timers.size >= 128) return 0;
            timers.set(++serial,{at:Date.now()+Math.max(0,Math.floor(+ms||0)),fn:()=>fn(...args)});
            return serial;
        },
        clearTimeout:id=>timers.delete(id),
        setInterval(fn,ms=0,...args){
            if(typeof fn!=="function" || timers.size>=128) return 0;
            const every=Math.max(20,Math.floor(+ms||0));
            timers.set(++serial,{at:Date.now()+every,every,fn:()=>fn(...args)});
            return serial;
        },
        clearInterval:id=>timers.delete(id),
        fetch(src,opts={}) {
            return new Promise((resolve,reject)=>{
                src=String(src);
                if ((opts.method || "GET").toUpperCase() !== "GET" || pending.size>=16 || fetches>=64 || src.length>2048)
                    return reject(new TypeError("Unsupported request or request limit reached"));
                fetches++;
                pending.set(++serial,{resolve,reject}); requests.push([serial,src]);
            });
        },
        __dispatch([id,type,value,checked]) {
            prevented=false;
            if (id==="ready") {readyState="interactive";document.emit("DOMContentLoaded");globals.emit("load");globalThis.onload?.();readyState="complete";}
            else if (id==="resize") resize(type,value,checked);
            else if (id==="submit") {
                const form=nodes.get(type);
                const button=nodes.get(value);
                prevented=!form || (checked && !button?.emit("click")) || !form.emit("submit");
            }
            else if (id==="response") {
                const p=pending.get(type);
                pending.delete(type);
                if(!p) return;
                if (value) p.resolve({ok:value>=200 && value<300,status:value,text:async()=>checked,json:async()=>JSON.parse(checked)});
                else p.reject(new TypeError("Network request blocked or failed"));
            } else if (id!=="tick") {
                const el=nodes.get(id);
                if (el) {
                    el.attrs.set("value",value);
                    if (checked) el.attrs.set("checked",""); else el.attrs.delete("checked");
                    el.emit(type);
                }
            }
            for (const [key,t] of [...timers]) if (t.at<=Date.now()) {
                if(t.every)t.at=Date.now()+t.every;else timers.delete(key);
                t.fn();
            }
        },
        __changes() {
            const delay=timers.size?Math.max(0,Math.min(...[...timers.values()].map(t=>t.at))-Date.now()):null;
            const result=JSON.stringify({ops,requests,delay,prevented,title:titleDirty?title:null,storage:storageDirty?localStorage.dump():null});
            ops=[]; requests=[]; titleDirty=false; storageDirty=false;
            return result;
        }
    });
})();
