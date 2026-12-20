const show=(...a)=>console.log(a.map(s=>String(s).replace(/\u202f/g,'<N>').replace(/\u2009/g,'<T>').replace(/\u00a0/g,'<B>')).join(' | '));
{
const r = new Intl.RelativeTimeFormat('en',{numeric:'auto'});
show(r.format(-1,'day'), r.format(3,'hours'), r.format(0,'year'), r.format(-5,'minute'));
show(new Intl.RelativeTimeFormat('ja',{numeric:'auto'}).format(-3,'day'), new Intl.RelativeTimeFormat('ja').format(2,'hour'));
show(JSON.stringify(r.formatToParts(1000.5,'day')));
const p=new Intl.PluralRules('en'); show(p.select(1),p.select(2),p.select(1.5),new Intl.PluralRules('en',{type:'ordinal'}).select(22), new Intl.PluralRules('en',{type:'ordinal'}).select(13));
show(JSON.stringify(new Intl.PluralRules('en',{type:'ordinal'}).resolvedOptions()));
show(new Intl.ListFormat('en').format(['a','b','c']), new Intl.ListFormat('en-GB',{type:'disjunction'}).format(['a','b','c']), new Intl.ListFormat('ja').format(['a','b','c']));
const l=new Intl.Locale('en-Latn-US-u-hc-h12'); show(l.toString(), l.language, l.hourCycle, l.baseName, new Intl.Locale('ja').maximize().toString(), new Intl.Locale('zh-Hans-CN').minimize().toString());
try{ Intl.getCanonicalLocales('en_US') }catch(e){ show(e.name, e.message) }

}
{
const dn=(l,t,c,o)=>new Intl.DisplayNames(l,{type:t,...o}).of(c);
show(dn('en','region','JP'), dn('ja','region','US'), dn('en','language','en-US'), dn('en','language','fr-CA'), dn('ja','language','ja'), dn('en','currency','USD'), dn('ja','currency','JPY'), dn('en','region','ZZ'), dn('en','calendar','gregory'));
try { new Intl.DisplayNames('en') } catch(e){ show(e.name) }
show(typeof Intl.supportedValuesOf, Intl.supportedValuesOf('currency').includes('JPY'), Intl.supportedValuesOf('timeZone').includes('Asia/Tokyo'));

}
