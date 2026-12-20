const show=(...a)=>console.log(a.map(s=>String(s).replace(/\u202f/g,'<N>').replace(/\u2009/g,'<T>').replace(/\u00a0/g,'<B>')).join(' | '));
{
show(['b','a','B','A','é','e','z','Z','10','9','_x','-x',' x'].sort((a,b)=>a.localeCompare(b)).join('|'));
show(['a10','a9','a2'].sort(new Intl.Collator('en',{numeric:true}).compare).join(','));
show('a'.localeCompare('A'), 'a'.localeCompare('a'), 'résumé'.localeCompare('resume'), 'a'.localeCompare('A',undefined,{sensitivity:'base'}), 'ä'.localeCompare('a','de',{sensitivity:'base'}));
show(['ひら','カタ','漢字','abc','ABC','αβγ','яблоко'].sort((a,b)=>a.localeCompare(b)).join('|'));
show('I'.toLocaleLowerCase('tr'), 'i'.toLocaleUpperCase('tr'), 'I'.toLocaleLowerCase('en'));
show(JSON.stringify(new Intl.Collator().resolvedOptions()));

}
