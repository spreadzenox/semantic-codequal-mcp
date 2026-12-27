using System; using System.Collections.Generic; using System.Diagnostics; using System.Linq; using System.Text.RegularExpressions;
double Ns(long units, Action f) { double b = 1e18; for (int i = 0; i < 7; i++) { var w = Stopwatch.StartNew(); f(); b = Math.Min(b, w.Elapsed.TotalNanoseconds); } return Math.Round(b / units, 3); }
const int N = 20000; var xs = Enumerable.Range(0, N).Select(i => $"k{i:D5}").ToList(); long sink = 0;
Console.WriteLine($"step {Ns(N * 7, () => { foreach (var x in xs) sink = sink + x.Length * 2; })} scan {Ns(50 * N, () => { for (int i = 0; i < 50; i++) if (xs.Contains("absent")) sink++; })} " +
  $"find {Ns(50 * N, () => { for (int i = 0; i < 50; i++) if (xs.FirstOrDefault(x => x == "absent") != null) sink++; })} hash {Ns(5 * N, () => { for (int i = 0; i < 5; i++) sink += xs.ToHashSet().Count; })} " +
  $"byte {Ns(5000L * 5000 * 15, () => { var s = ""; for (int i = 0; i < 5000; i++) s += "012345678901234567890123456789"; sink += s.Length; })} compile {Ns(100, () => { for (int i = 0; i < 100; i++) new Regex(@"^(\w+)-(\d+)\.txt$"); })}");
