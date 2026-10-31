print('MILESTONE {"stage":"first_js","internal_ms":0,"value":"entry"}');
var __ms_t0=Date.now();
var __name_count=__KEY_COUNT__, __rounds=__ROUNDS__;

function makeRecords(count) {
    // Neither complete prefix nor complete property names occur as literals.
    var prefix=String.fromCharCode(114,116,95,107,101,121,95);
    var record={}, other={}, keys=[], absent=[];
    for(var i=0;i<count;i++) {
        var key=prefix+i;
        keys.push(key);
        record[key]=i+1;
        var missing=prefix+(count+i);
        absent.push(missing);
        // Register the nearby name on a distinct record, while it remains
        // absent from both the tested record and its prototype holder.
        other[missing]=i+1;
    }
    return {record:record,other:other,holder:Object.create(record),keys:keys,absent:absent};
}

function enumerateRecords(state, rounds) {
    var sum=0, record=state.record, expected=state.keys;
    for(var round=0;round<rounds;round++) {
        var keys=Object.keys(record);
        if(keys.length!==expected.length) throw new Error('own key count');
        for(var i=0;i<keys.length;i++) {
            if(keys[i]!==expected[i]) throw new Error('own key order');
            sum+=record[keys[i]];
        }
        var seen=0;
        for(var key in record) {
            if(key!==expected[seen]) throw new Error('for-in order');
            sum+=record[key];
            seen++;
        }
        if(seen!==expected.length) throw new Error('for-in count');
    }
    return sum;
}

function probeRecords(state, rounds) {
    var sum=0, record=state.record, holder=state.holder, absent=state.absent;
    for(var round=0;round<rounds;round++) {
        for(var i=0;i<absent.length;i++) {
            var key=absent[i];
            if(record[key]!==undefined || key in record) throw new Error('own miss');
            if(holder[key]!==undefined || key in holder) throw new Error('inherited miss');
            sum+=4;
        }
    }
    return sum;
}

var __state=makeRecords(__name_count);
if(Object.keys(__state.other).length!==__name_count) throw new Error('registered probe keys');
print('MILESTONE '+JSON.stringify({stage:'library_ready',internal_ms:Date.now()-__ms_t0,
    value:'runtime-key-count='+__name_count}));
var __first_enum=enumerateRecords(__state,1), __first_probe=probeRecords(__state,1);
var __first_digest=__first_enum+':'+__first_probe;
print('MILESTONE '+JSON.stringify({stage:'first_result',internal_ms:Date.now()-__ms_t0,
    value:__first_digest}));
if(__first_enum!==__name_count*(__name_count+1) || __first_probe!==4*__name_count)
    throw new Error('first checksum');
print('MILESTONE '+JSON.stringify({stage:'first_verified',internal_ms:Date.now()-__ms_t0,
    value:__first_digest}));

var __batch_start=Date.now();
var __enum=enumerateRecords(__state,__rounds), __enum_end=Date.now();
print('MILESTONE '+JSON.stringify({stage:'enumeration_done',internal_ms:Date.now()-__ms_t0,
    value:String(__enum),rounds:__rounds,key_visits:2*__name_count*__rounds,
    work_ms:__enum_end-__batch_start}));
var __probe_start=Date.now();
var __probe=probeRecords(__state,__rounds), __probe_end=Date.now();
if(__enum!==__rounds*__name_count*(__name_count+1) || __probe!==4*__rounds*__name_count)
    throw new Error('repeated checksum');
var __digest=__name_count+':'+__rounds+':'+__enum+':'+__probe;
print('MILESTONE '+JSON.stringify({stage:'later_batch',internal_ms:Date.now()-__ms_t0,
    value:__digest,iterations:__rounds,batch_ms:__probe_end-__batch_start,
    enum_ms:__enum_end-__batch_start,probe_ms:__probe_end-__probe_start,
    absent_lookups:4*__name_count*__rounds}));
print('RESULT '+JSON.stringify({workload:'runtime-name-properties',iterations:__rounds,digest:__digest}));
print('MILESTONE '+JSON.stringify({stage:'program_done',internal_ms:Date.now()-__ms_t0,
    value:__digest}));
