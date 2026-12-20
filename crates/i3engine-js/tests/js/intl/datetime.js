const show=(...a)=>console.log(a.map(s=>String(s).replace(/\u202f/g,'<N>').replace(/\u2009/g,'<T>').replace(/\u00a0/g,'<B>')).join(' | '));
{
const d = new Date(Date.UTC(2024, 11, 13, 6, 4, 5, 123));
const f = (l,o)=>new Intl.DateTimeFormat(l,o).format(d);
show(f('en-US',{timeZone:'UTC'}));
show(f('ja-JP',{timeZone:'Asia/Tokyo'}));
show(f('en-US',{timeZone:'Asia/Tokyo',dateStyle:'full',timeStyle:'long'}));
show(f('en-US',{month:'short',day:'numeric',year:'numeric',timeZone:'UTC'}));
show(f('en-GB',{dateStyle:'long',timeZone:'UTC'}));
show(f('ja-JP',{year:'numeric',month:'long',day:'numeric',timeZone:'Asia/Tokyo'}));
show(f('ja-JP',{dateStyle:'full',timeStyle:'full',timeZone:'Asia/Tokyo'}));
show(d.toLocaleString('en-US',{timeZone:'America/New_York'}));
show(d.toLocaleDateString('en-GB',{timeZone:'UTC'}), d.toLocaleTimeString('ja-JP',{timeZone:'Asia/Tokyo'}));
show(f('en-US',{hour:'numeric',minute:'2-digit',hour12:false,timeZone:'UTC'}), f('en-US',{weekday:'long',timeZone:'UTC'}));
show(f('en-US',{timeZone:'UTC',timeZoneName:'short',hour:'numeric'}), f('en-US',{timeZone:'America/Los_Angeles',timeZoneName:'long',hour:'numeric'}));
show(JSON.stringify(new Intl.DateTimeFormat('en-US',{timeZone:'UTC'}).formatToParts(d)));
show(JSON.stringify(new Intl.DateTimeFormat('en-US',{timeZone:'UTC'}).resolvedOptions()));
const e = new Date(Date.UTC(2024, 11, 15, 8, 4, 5));
show(new Intl.DateTimeFormat('en-US',{month:'short',day:'numeric',year:'numeric',timeZone:'UTC'}).formatRange(d,e));
show(new Intl.DateTimeFormat('en-US',{hour:'numeric',minute:'numeric',timeZone:'UTC'}).formatRange(d,new Date(+d+7200000)));
show(d.toLocaleString(), d.toLocaleDateString('en-US',{dateStyle:'medium'}));
show(JSON.stringify(new Intl.DateTimeFormat().resolvedOptions()));
show(JSON.stringify(new Intl.DateTimeFormat('en-US',{hour:'numeric',timeZone:'UTC'}).resolvedOptions()));

}
{
const d = new Date(Date.UTC(2024, 0, 5, 15, 4, 5, 123));
const o=(l,x)=>d.toLocaleString(l,{timeZone:'Asia/Tokyo',...x});
show(o('en-GB'), o('ja-JP'), o('en-US'), o('en-US',{timeZoneName:'short'}), o('ja-JP',{timeZoneName:'short'}));
show(o('en-GB',{dateStyle:'full'}), o('en-GB',{dateStyle:'short',timeStyle:'short'}), o('en-GB',{weekday:'long',year:'numeric',month:'long',day:'numeric'}));
show(o('en-US',{weekday:'short',month:'short',day:'numeric'}), o('en-US',{month:'long',year:'numeric'}), o('en-US',{year:'2-digit',month:'2-digit',day:'2-digit'}));
show(o('en-US',{hour:'numeric'}), o('en-US',{hour:'numeric',hour12:false}), o('ja-JP',{hour:'numeric',minute:'numeric',hour12:true}), o('en-US',{minute:'2-digit',second:'2-digit'}));
show(o('en-US',{fractionalSecondDigits:3,second:'numeric'}), o('en-US',{era:'short',year:'numeric'}), o('en-US',{dayPeriod:'long',hour:'numeric'}));
show(o('en-US',{timeStyle:'full'}), o('ja-JP',{timeStyle:'long'}), o('en-GB',{timeStyle:'long'}));
show(o('de-DE'), o('fr'), o('xx'), o('en-AU'));
show(o('ja-JP',{dateStyle:'long',timeStyle:'short'}), o('ja-JP',{dateStyle:'medium'}), o('ja-JP',{dateStyle:'short'}));
show(new Intl.DateTimeFormat('en-US',{timeZone:'Asia/Tokyo',month:'short',day:'numeric',hour:'numeric',minute:'2-digit'}).format(d));
show(new Intl.DateTimeFormat('en-US',{timeZone:'UTC',month:'long',day:'numeric',year:'numeric',hour:'numeric',minute:'numeric'}).format(d));
show(Intl.DateTimeFormat('en').format(d), Intl.DateTimeFormat.name, Intl.DateTimeFormat.length);
show(JSON.stringify(new Intl.DateTimeFormat('en-GB',{timeZone:'Asia/Kolkata',hour:'numeric'}).resolvedOptions()));
show(JSON.stringify(new Intl.DateTimeFormat('en-US',{timeZone:'asia/calcutta'}).resolvedOptions().timeZone), new Intl.DateTimeFormat('en-US',{timeZone:'+09:00'}).resolvedOptions().timeZone, new Intl.DateTimeFormat('en-US',{timeZone:'Etc/UTC'}).resolvedOptions().timeZone);
try { new Intl.DateTimeFormat('en',{timeZone:'Mars/X'}) } catch(e) { show(e.name, e.message) }
try { d.toLocaleDateString('en',{timeStyle:'short'}) } catch(e) { show(e.name, e.message) }
try { new Intl.DateTimeFormat('en',{dateStyle:'short',year:'numeric'}) } catch(e) { show(e.name, e.message) }
show(new Date(NaN).toLocaleString(), (1234.5).toLocaleString('de-DE'), (1234.5).toLocaleString(), (12345678n).toLocaleString('en-US'), (0.5).toLocaleString(undefined,{style:'percent'}));

}
