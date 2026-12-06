#!/usr/bin/env python3
"""Run the 15 Node-exact fixtures against the current feature build."""
import argparse,pathlib,subprocess
p=argparse.ArgumentParser();p.add_argument("offscript");a=p.parse_args()
root=pathlib.Path(__file__).resolve().parents[3]
names=['intl-locale','intl-locale-lazy','intl-supported-values','intl-display-names','intl-segmenter','intl-duration-format','intl-locale-regions','intl-parts-lazy-freeze','intl-parts-lazy-replace','intl-locale-transforms','intl-parts-intrinsics','intl-parts-lazy-seal','intl-parts-lazy-descriptors','intl-locale-host-fastpath','intl-parts-option-types']
for name in names:
 r=subprocess.run([a.offscript,'run',str(root/f'tests/js/{name}.js')],capture_output=True,text=True,check=True,timeout=180)
 assert r.stdout==(root/f'tests/js/{name}.stdout').read_text(),name
 print(name+' ok',flush=True)
