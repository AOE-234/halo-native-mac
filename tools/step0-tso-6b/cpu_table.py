"""CPU use per thread between two moments of a thread_cpu.c recording. usage: cpu_table.py FILE.csv FROM_S TO_S"""
import collections
import csv
import sys


def main(path: str, begin: float, end: float) -> None:
    seen: dict[tuple[str, str, str], list[tuple[int, int, int, int]]] = collections.defaultdict(list)
    with open(path) as f:
        for r in csv.DictReader(f):
            if begin * 1000 <= int(r["t_ms"]) <= end * 1000:
                seen[r["pid"], r["process"], r["thread"] + " " + r["name"]].append(
                    (int(r["t_ms"]), int(r["user_ns"]), int(r["system_ns"]), int(r["running"])))
    rows = []
    for key, v in seen.items():
        ms = v[-1][0] - v[0][0]
        if ms > 0:
            rows.append(((v[-1][1] - v[0][1]) / ms / 1e4, (v[-1][2] - v[0][2]) / ms / 1e4, sum(x[3] for x in v) / len(v), key))
    rows.sort(key=lambda r: -r[0] - r[1])
    print("percent of one core: user, system; share of samples found running")
    for user, system, running, key in rows:
        if user + system > 0.3:
            print(f"{user:7.1f} {system:6.1f} {running:5.2f}  {' '.join(key)}")
    print(f"{sum(r[0] for r in rows):7.1f} {sum(r[1] for r in rows):6.1f}        all")


if __name__ == "__main__":
    main(sys.argv[1], float(sys.argv[2]), float(sys.argv[3]))
