var next = function probeTarget(x) { return (x + 1) | 0; };
print(next(1));
function probeCounter(n) { var s=0; for(var i=0;i<n;i++)s=s+1; return s; }
function probeSum(a,n) { var s=0; for(var i=0;i<n;i++)s=(s+a[i&1023])|0; return s; }
