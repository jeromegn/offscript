"""Archived driver; PAGE_PROBE_ROOT selects the original output directory (verified/ for memory)."""
import pathlib,os,subprocess,sys
R=pathlib.Path(os.environ.get("PAGE_PROBE_ROOT", str(pathlib.Path(__file__).resolve().parent))).resolve()
name=sys.argv[1];env=os.environ.copy();env.update(FERROSCRIPT_CACHE_DIR=str(R/'cache'/name),FERROSCRIPT_TIER_DETERMINISTIC='1')
for i in range(300):
 p=subprocess.run(['taskset','-c','14',str(R.parent/'direct-calls-round2/checked/bin'/('baseline' if name=='base' else 'after')),'run','--tiered','/data/ferro-agents/shared-bench/page.js'],env=env,stdout=subprocess.DEVNULL)
 if p.returncode:sys.exit(p.returncode)
