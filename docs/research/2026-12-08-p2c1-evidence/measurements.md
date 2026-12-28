> Historical record. For current scope and status see [work/2-s1.md](../../work/2-s1.md).

| history | target | rows | path | samples | total ms | decode ms | materialization ms | index ms | questions | index reads |
|---|---|---|---|---|---|---|---|---|---|---|
| C2-k0 | text | 160,702 | entry | 3 | 1365.1 | 885.5 | 440.1 | 0.000 | 0 | 0 |
| C2-k0 | text | 160,702 | apply | 3 | 1432.5 | 919.9 | 471.1 | 0.000 | 0 | 0 |
| C2-k10000 | text | 170,702 | entry | 3 | 1440.5 | 934.8 | 453.4 | 0.000 | 0 | 0 |
| C2-k10000 | text | 170,702 | apply | 3 | 1461.4 | 946.5 | 462.6 | 0.000 | 0 | 0 |
| D | text | 1,000 | entry | 3 | 6.2 | 5.7 | 0.4 | 0.004 | 3 | 5 |
| D | text | 1,000 | apply | 3 | 6.4 | 5.8 | 0.5 | 0.000 | 0 | 0 |
| D | text | 10,000 | entry | 3 | 65.3 | 59.0 | 5.3 | 0.010 | 3 | 5 |
| D | text | 10,000 | apply | 3 | 68.2 | 60.5 | 6.0 | 0.000 | 0 | 0 |
| D | text | 100,000 | entry | 3 | 631.9 | 563.0 | 58.7 | 0.027 | 3 | 5 |
| D | text | 100,000 | apply | 3 | 663.2 | 583.4 | 67.5 | 0.000 | 0 | 0 |
| D | tree | 1,000 | entry | 3 | 6.4 | 5.7 | 0.5 | 0.005 | 4 | 6 |
| D | tree | 1,000 | apply | 3 | 6.4 | 5.8 | 0.5 | 0.000 | 0 | 0 |
| D | tree | 10,000 | entry | 3 | 64.8 | 55.9 | 7.4 | 0.009 | 4 | 6 |
| D | tree | 10,000 | apply | 3 | 63.7 | 55.6 | 7.2 | 0.000 | 0 | 0 |
| D | tree | 100,000 | entry | 3 | 745.7 | 572.0 | 137.3 | 0.013 | 4 | 6 |
| D | tree | 100,000 | apply | 3 | 725.4 | 584.1 | 128.5 | 0.000 | 0 | 0 |

| history | target | rows | path | per-Undo questions | per-Undo index reads | materialization with index, median µs |
|---|---|---|---|---|---|---|
| C2-k0 | text | 160,702 | entry | 0 | 0 | 91376.5 |
| C2-k0 | text | 160,702 | apply | 0 | 0 | 101942.2 |
| C2-k10000 | text | 170,702 | entry | 0 | 0 | 96608.0 |
| C2-k10000 | text | 170,702 | apply | 0 | 0 | 98676.4 |
| D | text | 1,000 | entry | 2 | 4 | 7.2 |
| D | text | 1,000 | apply | 0 | 0 | 3.3 |
| D | text | 10,000 | entry | 2 | 4 | 11.5 |
| D | text | 10,000 | apply | 0 | 0 | 4.2 |
| D | text | 100,000 | entry | 2 | 4 | 24.3 |
| D | text | 100,000 | apply | 0 | 0 | 3.4 |
| D | tree | 1,000 | entry | 2 | 4 | 6.0 |
| D | tree | 1,000 | apply | 0 | 0 | 2.8 |
| D | tree | 10,000 | entry | 2 | 4 | 8.6 |
| D | tree | 10,000 | apply | 0 | 0 | 2.8 |
| D | tree | 100,000 | entry | 2 | 4 | 39.1 |
| D | tree | 100,000 | apply | 0 | 0 | 84.8 |
