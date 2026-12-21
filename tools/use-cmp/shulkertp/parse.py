import re,sys
t=open(sys.argv[1],errors='replace').read()
cells={}
for l in open('cells.txt'):
    k,x,y,z=l.split(); cells[(int(x),int(y),int(z))]=k
for m in re.finditer(r'"position" : \{\s*"x" : ([-\d.]+),\s*"y" : ([-\d.]+),\s*"z" : ([-\d.]+)',t):
    x,y,z=[float(v) for v in m.groups()]
    c=(int(x//1),int(round(y)),int(z//1))
    print(c, cells.get(c,'A' if c==(8,10,8) else '?'))
