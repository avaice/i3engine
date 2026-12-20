const show=(...a)=>console.log(a.map(s=>String(s).replace(/\u202f/g,'<N>').replace(/\u2009/g,'<T>').replace(/\u00a0/g,'<B>')).join(' | '));
{
const seg=(g,s,l='en')=>[...new Intl.Segmenter(l,{granularity:g}).segment(s)].map(x=>x.segment+(x.isWordLike===undefined?'':(x.isWordLike?'*':'')));
show(JSON.stringify(seg('grapheme','a👨‍👩‍👧b🇯🇵🇺🇸é각')));
show(JSON.stringify(seg('word',"Hello, world! It's 3.14 and 1,000 e-mail 日本語のテキスト")));
show(JSON.stringify(seg('sentence',"Hello world. How are you? I'm fine! Dr. smith said so. 今日は晴れ。明日は雨。")));
const sg=new Intl.Segmenter('en',{granularity:'word'}).segment('foo bar');
show(JSON.stringify(sg.containing(5)), sg.containing(10));
show(Object.prototype.toString.call(sg[Symbol.iterator]()));

}
