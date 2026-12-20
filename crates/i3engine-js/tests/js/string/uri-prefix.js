function inspect(f, value) {
    try {
        const s = f(value);
        let result = '';
        for (let i=0;i<s.length;++i) result += (i===0?'':',') + s.charCodeAt(i);
        console.log(result);
    } catch (err) {
        console.log(err.name);
    }
}
const enc = [encodeURI, encodeURIComponent];
const dec = [decodeURI, decodeURIComponent];
for (const f of enc) for (const s of ['', 'ReadMe-2026_04.BIN', ";/?:@&=+$,#-_.!~*'()", 'Aéÿ東京 +? 🦊', 'plain-then-%2F', 'a\uDC00', 'a\uD800', 'a\uD800B', '\uD83E\uDD8A', 5, undefined]) inspect(f,s);
for (const f of dec) for (const s of ['', 'plain_é東京_🦊', 'raw\uD800', 'prefix%41suffix', 'foo%2f%3f%3B%23', '%2B%20%2f%5B%25', '%E6%97%A5%C3%A9', 'x%f0%9F%A6%8Ay', '%', '%F0%9F', '%XX', '%C0%80', '%ED%A0%80', '%80', '%F4%90%80%80', '\u00ff%41']) inspect(f,s);
const o = { toString() { console.log('convert'); return "text%3A"; }};
inspect(decodeURIComponent,o);
inspect(encodeURI,Symbol("URI"));
const p = { toString() { console.log("raise"); throw new RangeError("coercion"); } };
inspect(encodeURIComponent,p);
