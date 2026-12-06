#!/usr/bin/env python3
"""Exact Node check for the explicitly enabled dictionary feature."""
import json,pathlib,subprocess,tempfile
root=pathlib.Path(__file__).resolve().parents[3]
source='''for (const [locale,text] of [["th","ภาษาไทย"],["ja","こんにちは世界"],["zh","你好世界"]]) { const s=new Intl.Segmenter(locale,{granularity:"word"});print(JSON.stringify([locale,Array.from(s.segment(text),x=>[x.segment,x.index,x.isWordLike])])); }'''
node='/nix/store/zvj0hl7rhh0ccr5vkcg3ijs3xm3sgyac-nodejs-24.16.0/bin/node'
with tempfile.TemporaryDirectory(dir=root/'target',prefix='intl-dict-') as tmp:
 path=pathlib.Path(tmp)/'probe.js';path.write_text(source)
 expected=subprocess.run([node,'-e','global.print=console.log;require('+json.dumps(str(path))+')'],capture_output=True,text=True,check=True).stdout
 actual=subprocess.run([str(root/'target/test262/offscript'),'run',str(path)],capture_output=True,text=True,check=True).stdout
 assert actual==expected,{'node':expected,'offscript':actual}
 print(actual,end='')
