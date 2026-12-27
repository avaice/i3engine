const show=(...a)=>console.log(a.map(s=>String(s).replace(/\u202f/g,'<N>').replace(/\u2009/g,'<T>').replace(/\u00a0/g,'<B>')).join(' | '));
{
const nf = (l,o,x)=>new Intl.NumberFormat(l,o).format(x);
show(nf('en-US',{},1234567.891));
show(nf('en-US',{style:'currency',currency:'USD'},1234.5));
show(nf('ja-JP',{style:'currency',currency:'JPY'},1234.5));
show(nf('en-US',{notation:'compact'},1234), nf('en-US',{notation:'compact'},999999), nf('en-US',{notation:'compact',compactDisplay:'long'},1234567));
show(nf('ja',{notation:'compact'},123456), nf('ja',{notation:'compact'},1234));
show(nf('en',{style:'percent'},0.256), nf('en',{style:'unit',unit:'kilometer-per-hour'},50), nf('en',{style:'unit',unit:'liter',unitDisplay:'long'},16));
show(nf('en',{notation:'scientific'},123456), nf('en',{notation:'engineering'},123456));
show(nf('en',{maximumFractionDigits:2},1.005), nf('en',{maximumSignificantDigits:3},123456), nf('en',{minimumFractionDigits:2},5));
show(nf('en',{signDisplay:'always'},5), nf('en',{style:'currency',currency:'USD',currencySign:'accounting'},-5));
show(JSON.stringify(new Intl.NumberFormat('en',{style:'currency',currency:'EUR'}).formatToParts(-1234.5)));
show(JSON.stringify(new Intl.NumberFormat().resolvedOptions()));
show(nf('en',{},123456789012345678901234567890n));
show(Intl.getCanonicalLocales('EN-us'), typeof Intl, Object.prototype.toString.call(Intl));
show(Intl.NumberFormat.supportedLocalesOf(['en-US','fr','ja']));

}
{
const n=(o,x,l='en-US')=>{try{return new Intl.NumberFormat(l,o).format(x)}catch(e){return e.name+':'+e.message}};
const vals=[0,-0,1,-1,0.5,1.005,123456.789,1e21,1e-7,NaN,Infinity,-Infinity,999999,0.000123,1234.5678,-5.5,"12345678901234567890.123456789",12345678901234567890n,99.995];
const opts=[{}, {maximumFractionDigits:0},{minimumFractionDigits:2},{maximumSignificantDigits:3},{minimumSignificantDigits:5},{style:'percent'},{style:'currency',currency:'USD'},{style:'currency',currency:'JPY'},{notation:'compact'},{notation:'compact',compactDisplay:'long'},{notation:'scientific'},{notation:'engineering'},{signDisplay:'always'},{signDisplay:'exceptZero'},{signDisplay:'negative'},{signDisplay:'never'},{useGrouping:false},{useGrouping:'min2'},{roundingIncrement:5,maximumFractionDigits:2,minimumFractionDigits:2},{roundingMode:'floor',maximumFractionDigits:0},{roundingMode:'halfEven',maximumFractionDigits:0},{trailingZeroDisplay:'stripIfInteger',minimumFractionDigits:2},{minimumIntegerDigits:4},{roundingPriority:'morePrecision',maximumFractionDigits:2,maximumSignificantDigits:3},{style:'unit',unit:'byte',unitDisplay:'long'},{style:'currency',currency:'EUR',currencyDisplay:'name'},{style:'currency',currency:'USD',currencySign:'accounting'}];
for (const o of opts) show(JSON.stringify(o), vals.map(v=>n(o,v)).join(' ; '));
show(n({notation:'compact'},123456789,'ja'), n({notation:'compact'},1e12,'ja'),n({notation:'compact'},1e16,'ja'),n({notation:'compact',compactDisplay:'long'},1e15,'en'));
show(n({style:'currency',currency:'CHF'},12.5), n({style:'currency',currency:'USD',currencyDisplay:'code'},12.5), n({style:'currency',currency:'USD'},-12.5,'en-GB'), n({style:'currency',currency:'USD'},12.5,'ja'), n({style:'currency',currency:'EUR'},12.5,'ja'));
show(new Intl.NumberFormat('en',{style:'unit',unit:'celsius'}).format(21), new Intl.NumberFormat('ja',{style:'unit',unit:'celsius',unitDisplay:'long'}).format(21), new Intl.NumberFormat('en',{style:'unit',unit:'mile-per-gallon'}).format(21));
show(new Intl.NumberFormat('en').formatRange(3,5), new Intl.NumberFormat('en',{style:'currency',currency:'USD',maximumFractionDigits:0}).formatRange(3,5), new Intl.NumberFormat('en').formatRange(3,3));
show(JSON.stringify(new Intl.NumberFormat('en',{notation:'compact'}).resolvedOptions()));
show(JSON.stringify(new Intl.NumberFormat('en',{notation:'compact',compactDisplay:'long'}).formatToParts(1234567)));
show(JSON.stringify(new Intl.NumberFormat('en',{notation:'scientific'}).formatToParts(-123456)));

}
{
// 整数へ変換されるオブジェクト
const f=new Intl.NumberFormat('en'), five={valueOf:()=>5}, big={valueOf:()=>1073741823};
show([new Number(5),five,big,{valueOf:()=>'7'},{valueOf:()=>9n},{valueOf:()=>true},{valueOf:()=>null}].map(v=>f.format(v)).join(' ; '));
show(f.formatToParts(five).length, f.formatRange(new Number(1),five));
}
