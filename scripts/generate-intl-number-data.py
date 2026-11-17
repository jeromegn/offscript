#!/usr/bin/env python3
"""Generate the NumberFormat supplement from pinned CLDR JSON, offline by default.
Use --fetch once to obtain the archive, then regenerate without network access.
Only the generated compact blob, generator and Unicode licence belong in Git.
"""
import argparse, hashlib, json, pathlib, re, struct, urllib.request, zipfile
VERSION='48.2.1'
URL=f'https://github.com/unicode-org/cldr-json/releases/download/{VERSION}/cldr-{VERSION}-json-full.zip'
SHA256='6435a529c9be2f9cbc57ba9d0e577c9c4aca90c109bb7156a4f057dfaf2a626f'
ROOT=pathlib.Path(__file__).resolve().parents[1]
UNITS=['acre','bit','byte','celsius','centimeter','day','degree','fahrenheit','fluid-ounce','foot','gallon','gigabit','gigabyte','gram','hectare','hour','inch','kilobit','kilobyte','kilogram','kilometer','liter','megabit','megabyte','meter','microsecond','mile','mile-scandinavian','milliliter','millimeter','millisecond','minute','month','nanosecond','ounce','percent','petabyte','pound','second','stone','terabit','terabyte','week','yard','year']
MISSING=set('bit byte celsius degree fahrenheit gigabit gigabyte kilobit kilobyte megabit megabyte percent petabyte terabit terabyte'.split())
WIDTHS=['short','narrow','long']; PLURALS=['zero','one','two','few','many','other']
UNIT,PER,COMPOSE,RANGE,SYMBOLS,PERCENT=range(0x46534e01,0x46534e07)
def fields(values):
    unique=[];indices=[]
    for s in values:
        if not s:indices.append(255);continue
        if s not in unique:unique.append(s)
        indices.append(unique.index(s))
    data=b'';offsets=[0]
    for s in unique:data+=s.encode();offsets.append(len(data))
    assert len(data)<65536 and len(unique)<255
    return bytes([len(indices),len(unique),*indices])+struct.pack('<'+'H'*len(offsets),*offsets)+data

def percent_pattern(pattern,symbol):
    out=[];quoted=False;numeric=False;i=0
    while i<len(pattern):
        c=pattern[i];i+=1
        if c=="'":
            if i<len(pattern) and pattern[i]=="'":out.append("'");i+=1
            else:quoted=not quoted
        elif not quoted and c in '#0@.,':
            if not numeric:out.append('{0}');numeric=True
        else:out.append(symbol if c=='%' and not quoted else ('\x02' if c=='-' and not quoted else c))
    assert '{0}' in ''.join(out)
    return ''.join(out)

def blob(records):
    groups={};payloads=[];ids={}
    for (marker,key),value in sorted(records.items()):
        if value not in ids:ids[value]=len(payloads);payloads.append(value)
        groups.setdefault(marker,[]).append((key.encode(),ids[value]))
    n=sum(map(len,groups.values()));header=8+16*len(groups)+4+12*n+4+8*len(payloads)+4+4
    keys=b''.join(k for g in groups.values() for k,_ in g);out=bytearray(b'FSI1'+struct.pack('<I',len(groups)))
    first=0
    for marker,g in groups.items():out+=struct.pack('<IIII',marker,0,first,len(g));first+=len(g)
    out+=struct.pack('<I',n);offset=header
    for g in groups.values():
        for key,i in g:out+=struct.pack('<III',offset,len(key),i);offset+=len(key)
    out+=struct.pack('<I',len(payloads));offset=header+len(keys)
    for p in payloads:out+=struct.pack('<II',offset,len(p));offset+=len(p)
    out+=struct.pack('<II',0,0);assert len(out)==header
    return bytes(out)+keys+b''.join(payloads)

def parts_blob(z):
    """Locale information missing from the carried preferred-calendar marker."""
    preferences=json.loads(z.read('cldr-core/supplemental/calendarPreferenceData.json'))['supplemental']['calendarPreferenceData']
    territories=json.loads(z.read('cldr-core/supplemental/territoryInfo.json'))['supplemental']['territoryInfo']
    hours=json.loads(z.read('cldr-core/supplemental/timeData.json'))['supplemental']['timeData']
    canonical={'gregorian':'gregory','ethiopic-amete-alem':'ethioaa'}
    records={}
    for region in sorted(set(territories)|set(preferences)):
        names=[canonical.get(name,name) for name in preferences.get(region,preferences['001'])]
        records[0x46534e10,'und-'+region]=fields([region,','.join(names)])
    records[0x46534e10,'und']=fields(['001',','.join(canonical.get(n,n) for n in preferences['001'])])
    for key,entry in hours.items():
        locale=('und-'+key) if re.fullmatch(r'[A-Z0-9]+',key) else key.replace('_','-')
        records[0x46534e11,locale]=fields([locale,{'h':'h12','H':'h23','K':'h11','k':'h24'}[entry['_preferred']]])
    records[0x46534e11,'und']=fields(['und',{'h':'h12','H':'h23','K':'h11','k':'h24'}[hours['001']['_preferred']]])
    # Calendar/field names and composition glue missing from ICU4X markers.
    calendar_codes=['buddhist','chinese','coptic','core','dangi','ethiopic','ethiopic-amete-alem','gregorian','hebrew','indian','islamic','islamic-civil','islamic-rgsa','islamic-tbla','islamic-umalqura','iso8601','japanese','persian','roc']
    date_fields=['era','year','quarter','month','week','weekday','day','dayperiod','hour','minute','second','zone']
    paths=set(z.namelist())
    for path in sorted(paths):
        if not path.startswith('cldr-localenames-full/main/') or not path.endswith('/localeDisplayNames.json'):continue
        locale=path.split('/')[2];names=json.loads(z.read(path))['main'][locale]['localeDisplayNames']
        calendars=names.get('types',{}).get('calendar',{})
        date_path=f'cldr-dates-full/main/{locale}/dateFields.json'
        if not calendars or date_path not in paths:continue
        dates=json.loads(z.read(date_path))['main'][locale]['dates']['fields']
        values=[names['localeDisplayPattern']['localePattern'],names['localeDisplayPattern']['localeSeparator']]
        for code in calendar_codes:values.extend(calendars.get(code+suffix,calendars.get(code,'')) for suffix in ('','-alt-short','-alt-narrow'))
        for code in date_fields:values.extend(dates.get(code+suffix,dates.get(code,{})).get('displayName','') for suffix in ('','-short','-narrow'))
        territories=json.loads(z.read(f'cldr-localenames-full/main/{locale}/territories.json'))['main'][locale]['localeDisplayNames']['territories']
        values.append(','.join(sorted(code for code in territories if '-alt-' not in code and territories.get(code+'-alt-short')==code)))
        records[0x46534e12,locale]=fields(values)
    currencies=json.loads(z.read('cldr-core/supplemental/currencyData.json'))['supplemental']['currencyData']['region']
    codes=sorted({code for rows in currencies.values() for row in rows for code,entry in row.items() if '_to' not in entry and entry.get('_tender')!='false'})
    records[0x46534e13,'und']=fields([','.join(codes)])
    return blob(records)

def locale_aliases(z):
    """BCP47 type aliases not yet exposed by ICU4X's canonicalizer."""
    rows={}
    for path in sorted(z.namelist()):
        if '/bcp47/' not in path or not path.endswith('.json'):continue
        for extension,keys in json.loads(z.read(path)).get('keyword',{}).items():
            for key,types in keys.items():
                if key.startswith('_'):continue
                def preferred(value):
                    seen=set()
                    while value in types and '_preferred' in types[value]:
                        assert value not in seen;seen.add(value);value=types[value]['_preferred']
                    return value
                for value,data in types.items():
                    if value.startswith('_'):continue
                    target=preferred(value)
                    aliases=[value] if value!=target else []
                    aliases+=data.get('_alias','').lower().split()
                    for alias in aliases:
                        if alias!=target and re.fullmatch('[a-z0-9]{3,8}(?:-[a-z0-9]{3,8})*',alias):rows[extension,key,alias]=target
    return ''.join(' '.join((*key,value))+'\n' for key,value in sorted(rows.items())).encode()

def main():
    p=argparse.ArgumentParser(description=__doc__);p.add_argument('--archive',type=pathlib.Path,default=pathlib.Path.home()/'.cache/ferroscript'/f'cldr-{VERSION}-json-full.zip');p.add_argument('--fetch',action='store_true');p.add_argument('--parts-output',type=pathlib.Path);p.add_argument('--aliases-output',type=pathlib.Path);p.add_argument('--output',type=pathlib.Path,default=ROOT/'crates/intl-host/data/number-supplement.bin');a=p.parse_args()
    if a.fetch and not a.archive.exists():
        a.archive.parent.mkdir(parents=True,exist_ok=True)
        with urllib.request.urlopen(URL) as r,a.archive.open('wb') as f:
            while data:=r.read(1048576):f.write(data)
    assert hashlib.sha256(a.archive.read_bytes()).hexdigest()==SHA256,'CLDR archive checksum mismatch'
    z=zipfile.ZipFile(a.archive)
    if a.aliases_output:
        aliases=locale_aliases(z);a.aliases_output.parent.mkdir(parents=True,exist_ok=True);a.aliases_output.write_bytes(aliases)
        print(json.dumps({'locale_alias_bytes':len(aliases)}))
    if a.parts_output:
        part_data=parts_blob(z);a.parts_output.parent.mkdir(parents=True,exist_ok=True);a.parts_output.write_bytes(part_data)
        print(json.dumps({'parts_bytes':len(part_data)}))
    parents=json.loads(z.read('cldr-core/supplemental/parentLocales.json'))['supplemental']['parentLocales']['parentLocale']
    plural_ranges=json.loads(z.read('cldr-core/supplemental/pluralRanges.json'))['supplemental']['plurals']
    def range_matrix(locale):
        rules=plural_ranges.get(locale,plural_ranges.get(locale.split('-')[0],{}))
        return ''.join(str(PLURALS.index(rules.get('pluralRange-start-'+a+'-end-'+b,'other'))) for a in PLURALS for b in PLURALS)
    by_locale={}
    for path in z.namelist():
        if not path.startswith('cldr-units-full/main/') or not path.endswith('/units.json'):continue
        locale=path.split('/')[2];units=json.loads(z.read(path))['main'][locale]['units'];rows={}
        for width_id,width in enumerate(WIDTHS):
            for name,entry in units[width].items():
                if '-' not in name:continue
                name=name.split('-',1)[1]
                if name in UNITS:
                    attr=str(width_id*len(UNITS)+UNITS.index(name))
                    if name in MISSING:rows[UNIT,attr]=fields([entry.get('unitPattern-count-'+c,'') for c in PLURALS])
                    if entry.get('perUnitPattern'):rows[PER,attr]=fields([entry['perUnitPattern']])
                elif '-per-' in name:
                    n,d=name.split('-per-',1)
                    if n in UNITS and d in UNITS:
                        attr=str(135+width_id*2025+UNITS.index(n)*45+UNITS.index(d))
                        rows[UNIT,attr]=fields([entry.get('unitPattern-count-'+c,'') for c in PLURALS])
            rows[COMPOSE,str(width_id)]=fields([units[width]['per']['compoundUnitPattern']])
        by_locale[locale]=rows
    for path in z.namelist():
        if not path.startswith('cldr-numbers-full/main/') or not path.endswith('/numbers.json'):continue
        locale=path.split('/')[2];numbers=json.loads(z.read(path))['main'][locale]['numbers'];rows=by_locale.setdefault(locale,{})
        for key,symbols in numbers.items():
            if not key.startswith('symbols-numberSystem-'):continue
            nu=key.split('symbols-numberSystem-')[1]
            pattern=numbers.get('percentFormats-numberSystem-'+nu,{}).get('standard','')
            if pattern:
                positive=percent_pattern(pattern.split(';')[0],symbols['percentSign'])
                signed=percent_pattern(pattern.split(';')[1],symbols['percentSign']) if ';' in pattern else '\x02'+positive
                rows[PERCENT,nu]=fields([positive]*6+[signed,symbols['plusSign'],symbols['minusSign']])
            # Decimal/group/sign fields stay in ICU's typed symbols marker.
            # Carry only the NaN/exponent fields absent from that schema.
            rows[SYMBOLS,nu]=fields([symbols.get(k,'') for k in ['nan','exponential']])
            m=numbers.get('miscPatterns-numberSystem-'+nu,{})
            if m:rows[RANGE,nu]=fields([m.get('range',''),symbols.get('approximatelySign',''),range_matrix(locale)])
        default=numbers['defaultNumberingSystem']
        rows[SYMBOLS,'']=rows[SYMBOLS,default]
        if (PERCENT,default) in rows:rows[PERCENT,'']=rows[PERCENT,default]
        if (RANGE,default) in rows:rows[RANGE,'']=rows[RANGE,default]
    records={}
    for locale,rows in sorted(by_locale.items()):
        parent=parents.get(locale,locale.rsplit('-',1)[0] if '-' in locale else 'und')
        inherited={} if locale=='und' else by_locale.get(parent,{})
        for (marker,attr),value in rows.items():
            if inherited.get((marker,attr))!=value:records[marker,locale+('\x1e'+attr if attr else '')]=value
    data=blob(records);a.output.parent.mkdir(parents=True,exist_ok=True);a.output.write_bytes(data)
    (a.output.parent/'UNICODE-LICENSE.txt').write_bytes(z.read('LICENSE'))
    source=(ROOT/'crates/intl-host/build.rs').read_text();langs=set(re.search(r'const DEFAULT_LOCALES: &str = "(.*?)";',source,re.S)[1].replace('\\\n','').split(','));langs={s.strip().split('-')[0] for s in langs}
    for language in tuple(langs):
        parent=parents.get(language)
        while parent and parent!='und':
            langs.add(parent.split('-')[0]);parent=parents.get(parent)
    selected={k:v for k,v in records.items() if k[1].split('\x1e')[0]=='und' or k[1].split('-')[0].split('\x1e')[0] in langs}
    print(json.dumps({'cldr':VERSION,'sha256':SHA256,'all_bytes':len(data),'default_bytes':len(blob(selected)),'records':len(records),'default_records':len(selected),'unit_order':UNITS},indent=2))
if __name__=='__main__':main()
