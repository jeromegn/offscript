'use strict';
var slotsOf=context[0];
var TypeErrorCtor=context[1];
var RangeErrorCtor=context[2];
var invoke=context[3];
var stringSplit=context[4];
var stringSlice=context[5];
var stringIndexOf=context[6];
var charCodeAt=context[7];
var toLowerCase=context[8];
var toUpperCase=context[9];
var isAsciiLetters=context[10];
var isDigit=context[11];
var isUnicodeType=context[12];
var GetOption=context[13];
var CoerceOptionsToObject=context[14];
var GetNumberOption=context[15];
var CanonicalizeLocaleList=context[16];
var ResolveLocale=context[17];
var SupportedLocales=context[18];
var numberingSystemData=context[19];
var arrayFromList=context[20];
var append=context[21];
var includes=context[22];
var init=context[23];
var create=context[24];
var ObjectCtor=context[25];
var builtin=context[26];
var constructorFor=context[27];
var getter=context[28];
var methods=context[29];
var defineProperty=context[30];
var iteratorSymbol=context[31];
var toStringTag=context[32];
var floor=context[33];
var call=context[34];
var OP_CANONICALIZE=context[35];
var OP_DEFAULT_LOCALE=context[36];
var OP_BEST_AVAILABLE=context[37];
var removeUnicodeExtension=context[38];
var unicodeExtension=context[39];
var unicodeKeyword=context[40];
var numberToDecimal=context[41];
var NumberFormatPrototype=context[42];
var InitializeNumberFormat=context[43];
var NUMBER_FORMAT=context[44];
var FormatNumeric=context[45];
var numberCall=context[46];
var OP_NF_FORMAT_PARTS=context[47];
var partsArray=context[48];
var listLiterals=context[49];
var BigIntCtor=context[50];
var ToString=context[51];
var ToNumber=context[52];
var isObject=context[53];
var CALENDARS=context[54];
var SANCTIONED_UNITS=context[55];
var indexIn=context[56];
var GetOptionsObject=context[57];
  function createDurationFormat() {
    var KIND=12,names=['years','months','weeks','days','hours','minutes','seconds','milliseconds','microseconds','nanoseconds'];
    var units=['year','month','week','day','hour','minute','second','millisecond','microsecond','nanosecond'];
    var textStyles=['long','short','narrow'],allStyles=['long','short','narrow','digital'];
    var prototype=create(ObjectCtor.prototype);
    function record(value){var s=slotsOf(value,KIND);if(s===undefined)throw new TypeErrorCtor('Incompatible Intl.DurationFormat receiver');return s;}
    function numeric(style){return style==='numeric'||style==='2-digit';}
    var DurationFormat=function DurationFormat(){
      if(new.target===undefined)throw new TypeErrorCtor('Intl.DurationFormat requires new');
      var proto=new.target.prototype,requested=CanonicalizeLocaleList(arguments[0]),options=GetOptionsObject(arguments[1]);
      GetOption(options,'localeMatcher','string',['lookup','best fit'],'best fit');
      var nu=GetOption(options,'numberingSystem','string',undefined,undefined);
      if(nu!==undefined&&!isUnicodeType(nu))throw new RangeErrorCtor('Invalid numberingSystem');
      var opt=create(null);opt.nu=nu;var r=ResolveLocale(requested,opt,['nu'],numberingSystemData);
      var style=GetOption(options,'style','string',allStyles,'short');
      var meta=invoke(stringSplit,call(20,r.dataLocale),'\x1f'),styles=[],displays=[],previous;
      for(var i=0;i<names.length;i++){
        var allowed=i<4?textStyles:i<7?['long','short','narrow','numeric','2-digit']:['long','short','narrow','numeric'];
        var field=GetOption(options,names[i],'string',allowed,undefined),displayDefault='always';
        if(field===undefined){
          if(style==='digital'){field=i<4?'short':'numeric';if(i<4||i>6)displayDefault='auto';}
          else if(numeric(previous)||previous==='fractional')field='numeric';
          else{field=style;displayDefault='auto';}
        }
        if(i>=7&&field==='numeric'){field='fractional';displayDefault='auto';}
        var display=GetOption(options,names[i]+'Display','string',['auto','always'],displayDefault);
        if(field==='fractional'&&display==='always')throw new RangeErrorCtor('Fractional units require auto display');
        if(previous==='fractional'&&field!=='fractional')throw new RangeErrorCtor('Fractional units must be contiguous');
        if(numeric(previous)){
          if(!numeric(field)&&field!=='fractional')throw new RangeErrorCtor('Numeric units must be contiguous');
          if(i===5||i===6)field='2-digit';
        }
        if(i===4&&numeric(field)&&meta[0]==='1')field='2-digit';
        append(styles,field);append(displays,display);previous=field;
      }
      var digits=GetNumberOption(options,'fractionalDigits',0,9,undefined);
      var cache=[undefined,undefined,undefined,undefined,undefined,undefined,undefined,undefined,undefined,undefined];
      return init(create(isObject(proto)?proto:prototype),KIND,[r.locale,r.dataLocale,r.nu,style,styles,displays,digits,meta[1],cache,[r.locale,'unit',style==='digital'?'short':style,r.dataLocale]]);
    };
    builtin(DurationFormat,'DurationFormat',true);constructorFor(DurationFormat,prototype,'Intl.DurationFormat',0);
    // Read the record in the specification's alphabetical order, converting
    // each value immediately, before observing the next property.
    function duration(input){
      if(!isObject(input)){if(typeof input==='string')throw new RangeErrorCtor('Duration strings are not supported');throw new TypeErrorCtor('Duration must be an object');}
      var values=[0,0,0,0,0,0,0,0,0,0],order=[3,4,8,7,5,1,9,6,2,0],seen=false,sign=0,mixed=false;
      for(var j=0;j<order.length;j++){
        var i=order[j],value=input[names[i]];if(value===undefined)continue;seen=true;value=ToNumber(value);
        if(value!==value||value===Infinity||value===-Infinity||floor(value)!==value)throw new RangeErrorCtor('Duration fields must be finite integers');
        var current=value<0?-1:value>0?1:0;if(current!==0){if(sign!==0&&sign!==current)mixed=true;sign=current;}
        values[i]=value<0?-value:value;
      }
      if(!seen)throw new TypeErrorCtor('Duration has no supported fields');
      if(mixed)throw new RangeErrorCtor('Mixed duration signs');
      for(var i=0;i<3;i++)if(values[i]>=4294967296)throw new RangeErrorCtor('Duration is too large');
      var seconds=values[3]*86400+values[4]*3600+values[5]*60+values[6]+values[7]/1000+values[8]/1000000+values[9]/1000000000;
      // The ordinary case needs no BigInts. Resolve the small boundary band
      // exactly so floating addition cannot admit an out-of-range duration.
      if(seconds>=9007199254739968){
        if(seconds>=9007199254742016)throw new RangeErrorCtor('Duration is too large');
        var total=BigIntCtor(values[3])*86400000000000n+BigIntCtor(values[4])*3600000000000n+BigIntCtor(values[5])*60000000000n+BigIntCtor(values[6])*1000000000n+BigIntCtor(values[7])*1000000n+BigIntCtor(values[8])*1000n+BigIntCtor(values[9]);
        if(total>=9007199254740992000000000n)throw new RangeErrorCtor('Duration is too large');
      }
      return [values,sign];
    }
    function amount(s,values,i){
      var end=i;while(end<9&&s[4][end+1]==='fractional')end++;
      var nonzero=values[i]!==0,hasFraction=false;
      for(var j=i+1;j<=end;j++)if(values[j]!==0){nonzero=true;hasFraction=true;}
      if(!hasFraction)return [numberToDecimal(values[i]),nonzero,end,end>i];
      var n=BigIntCtor(values[i]),scale=1n;
      for(var j=i+1;j<=end;j++){n=n*1000n+BigIntCtor(values[j]);scale*=1000n;}
      var integer=ToString(n/scale),fraction=ToString(n%scale),width=(end-i)*3;
      while(fraction.length<width)fraction='0'+fraction;
      return [integer+'.'+fraction,nonzero,end,true];
    }
    function formatter(s,i,fractional){
      var cache=s[8];if(cache[i]!==undefined)return cache[i];
      var options=create(null),style=s[4][i];options.numberingSystem=s[2];options.roundingMode='trunc';
      options.minimumFractionDigits=fractional&&s[6]!==undefined?s[6]:0;
      options.maximumFractionDigits=fractional?(s[6]===undefined?9:s[6]):0;
      if(numeric(style)){options.useGrouping=false;options.minimumIntegerDigits=style==='2-digit'?2:1;}
      else{options.style='unit';options.unit=units[i];options.unitDisplay=style;}
      var value=slotsOf(InitializeNumberFormat(create(NumberFormatPrototype),s[0],options),NUMBER_FORMAT);cache[i]=value;return value;
    }
    function field(s,i,a,negative,parts){
      var decimal=(negative?'-':'')+a[0],nf=formatter(s,i,a[3]);
      if(!parts)return FormatNumeric(nf,decimal);
      var result=partsArray(numberCall(OP_NF_FORMAT_PARTS,nf,decimal));
      for(var j=0;j<result.length;j++)defineProperty(result[j],'unit',{value:units[i],writable:true,enumerable:true,configurable:true});return result;
    }
    function literal(text){return {type:'literal',value:text};}
    function partition(s,input,parts){
      var d=duration(input),values=d[0],negative=d[1]<0,items=[],signed=false;
      for(var i=0;i<10;i++){
        if(s[4][i]==='fractional')continue;
        if(numeric(s[4][i])){
          // Numeric hour/minute/second fields form one list item. An omitted
          // middle minute is restored when both hours and seconds are shown.
          var last=i;while(last<6&&numeric(s[4][last+1]))last++;
          var amounts=[],visible=[];
          for(var j=i;j<=last;j++){var a=amount(s,values,j);append(amounts,a);append(visible,a[1]||s[5][j]==='always');}
          if(i===4&&last===6&&visible[0]&&visible[2])visible[1]=true;
          var combined=parts?[]:'',count=0;
          for(var j=i;j<=last;j++)if(visible[j-i]){
            if(count++>0){if(parts)append(combined,literal(s[7]));else combined+=s[7];}
            var result=field(s,j,amounts[j-i],negative&&!signed,parts);signed=true;
            if(parts){for(var k=0;k<result.length;k++)append(combined,result[k]);}else combined+=result;
          }
          if(count>0)append(items,combined);i=amounts[amounts.length-1][2];
        }else{
          var a=amount(s,values,i);
          if(a[1]||s[5][i]==='always'){append(items,field(s,i,a,negative&&!signed,parts));signed=true;}
          i=a[2];
        }
      }
      if(items.length===0)return parts?[]:'';
      if(items.length===1)return items[0];
      var strings=[];
      for(var i=0;i<items.length;i++){var text='';if(parts){for(var j=0;j<items[i].length;j++)text+=items[i][j].value;}else text=items[i];append(strings,text);}
      var literals=listLiterals(s[9],strings),result=parts?[]:'';
      for(var i=0;i<=items.length;i++){
        if(literals[i]!==''){if(parts)append(result,literal(literals[i]));else result+=literals[i];}
        if(i<items.length){if(parts){for(var j=0;j<items[i].length;j++)append(result,items[i][j]);}else result+=items[i];}
      }
      return result;
    }
    methods(DurationFormat,['supportedLocalesOf',({supportedLocalesOf(locales){return SupportedLocales(CanonicalizeLocaleList(locales),arguments[1]);}}).supportedLocalesOf]);
    methods(prototype,[
      'format',({format(input){return partition(record(this),input,false);}}).format,
      'formatToParts',({formatToParts(input){return partition(record(this),input,true);}}).formatToParts,
      'resolvedOptions',({resolvedOptions(){var s=record(this),result={locale:s[0],numberingSystem:s[2],style:s[3]};
        for(var i=0;i<names.length;i++){defineProperty(result,names[i],{value:s[4][i]==='fractional'?'numeric':s[4][i],writable:true,enumerable:true,configurable:true});defineProperty(result,names[i]+'Display',{value:s[5][i],writable:true,enumerable:true,configurable:true});}
        if(s[6]!==undefined)defineProperty(result,'fractionalDigits',{value:s[6],writable:true,enumerable:true,configurable:true});return result;
      }}).resolvedOptions
    ]);
    return DurationFormat;
  }


return createDurationFormat();
