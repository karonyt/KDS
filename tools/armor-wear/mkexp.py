# mkexp.py <元 level.dat> <書き出す level.dat>: Beta API（gametest）の実験を入れる
import sys
sys.path.insert(0, "/srv/bulk/work/armor-1595/bds")
from bedrock_leveldat import load, dump
v, rn, root = load(sys.argv[1])
ex = root.get("experiments", (10, {}))[1]
ex["gametest"] = (1, 1); ex["experiments_ever_used"] = (1, 1); ex["saved_with_toggled_experiments"] = (1, 1)
root["experiments"] = (10, ex)
dump(sys.argv[2], v, rn, root)
print(load(sys.argv[2])[2]["experiments"])
