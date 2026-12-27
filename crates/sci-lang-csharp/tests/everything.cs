#!/usr/bin/env dotnet
#:package Humanizer@2.14.1
#define TRACE
#nullable enable
extern alias Legacy;
global using System;
using System.Collections.Generic;
using static System.Math;
using Pair = (int Left, string Right);
using unsafe Raw = int*;

[assembly: AssemblyVersion("1.0"), CLSCompliant(true)]

using var log = new StreamWriter("log.txt");
await log.WriteLineAsync($"start {args.Length}");
static int Twice(int x) => x * 2;
return Twice(args.Length);

namespace Shop.Core
{
    /// <summary>Doc.</summary>
    [Serializable, Obsolete("old", error: false)]
    public abstract partial class Shape<T, U>(string name, int size = 3) : Base(name), IShape<T>, global::System.IDisposable
        where T : class, IComparable<T>, new()
        where U : struct
    {
        #region fields
        public const int Max = 10, Min = -1;
        private static readonly Dictionary<string, List<int?>> cache = new();
        volatile int state; // comment
        [NonSerialized] internal unsafe fixed byte buffer[128];
        public event EventHandler? Changed, Closed;
        #endregion

        static Shape() { }
        protected Shape(int a) : this("x", a) { state = a; }
        public Shape() : base("y") => state = 1;
        ~Shape() { Dispose(); }

        public int Side { get; private set; } = 5;
        public required string Label { get; init; }
        public double Area => Side * Side;
        public int Width
        {
            [Pure] get { return field; }
            protected set => field = value > 0 ? value : throw new ArgumentException(nameof(value));
        }
        public T this[int i, string key = "k"] { get => items[i]; set { items[i] = value; } }
        public int this[Index i] => 0;
        public event Action Moved { add { moved += value; } remove => moved -= value; }

        public abstract void Draw(ref int a, out string b, in T c, params int[] rest);
        [DllImport("user32.dll")] public static extern int Beep(uint f);
        void IShape<T>.Resize(int by) => Side += by;
        int IShape<T>.Count { get => 1; }
        public static Shape<T, U> operator +(Shape<T, U> a, Shape<T, U> b) => a;
        public static bool operator checked ++(Shape<T, U> a) { return true; }
        public static implicit operator int(Shape<T, U> s) => s.Side;
        public static explicit operator string?(Shape<T, U> s) { return null; }
        partial void OnReady();
        protected virtual async Task<int> LoadAsync<K>(K key, CancellationToken token = default) where K : IKey
        {
            await foreach (var (k, v) in Read(key).WithCancellation(token).ConfigureAwait(false)) { }
            await using var file = File.Open(key.Path);
            await using (var other = Open()) { }
            return await Task.FromResult(1);
        }
    }

    public interface IShape<in T> : IDisposable { int Count { get; } string this[int i] { get; set; } void Resize(int by); static abstract T Zero { get; } }
    public readonly ref partial struct Span2 { public readonly int A; }
    public record Point(int X, int Y = 0) : Origin(X, Y), IEquatable<Point>;
    public record struct Size { public int W; }
    [Flags] public enum Mode : byte { None, Read = 1 << 0, [Description("w")] Write = 2, All = Read | Write }
    public delegate TResult Map<in T, out TResult>(T value, ref int count) where T : notnull;
    public union Pet(Cat, Dog);
    file class Hidden;

    public static class Extensions
    {
        public static int WordCount(this string text, char split = ' ') => text.Split(split).Length;
        extension<T>(IEnumerable<T> source) where T : IKey
        {
            public bool IsEmpty => !source.Any();
            public T First2(int n) { return source.First(); }
        }
    }

    class Flow
    {
        IEnumerable<int> Iterate(int[] xs, object? o)
        {
            int i = 0, j;
            const string greeting = "hi";
            var (a, b) = (1, 2);
            (a, b) = (b, a);
            (int c, string d) = Get();
            (var e, _) = Get();
            i = j = 0;
            i++; --j; i += 2; o ??= new object(); i >>>= 1;
            for (int k = 0, m = 9; k < m; k++, m--) continue;
            for (;;) { break; }
            foreach (int x in xs) yield return x;
            foreach (KeyValuePair<string, int> p in map) if (p.Value > 1) i++; else if (i == 0) i--; else { ; }
            while (i < 10) i++;
            do { i--; } while (i > 0 && !done || i != 3);
            lock (gate) { i = 1; }
            using (var r = Open()) using (Other()) { }
            using (Stream s1 = A(), s2 = B()) Copy(s1, s2);
            unsafe
            {
                fixed (int* q = &xs[0], w = xs) { *q = 1; q->Value++; int** qq = &q; }
                int* block = stackalloc int[3];
                Span<int> init = stackalloc[] { 1, 2 };
                delegate*<int, void> fp = &Call;
                int size = sizeof(int) + sizeof(Size);
            }
            checked { i = i * 2; }
            unchecked { i = checked(i + 1) + unchecked((int)4000000000); }
            switch (i)
            {
                case 1:
                case 2: i = 3; break;
                case > 5 and < 9 when i % 2 == 0: goto case 1;
                case int n when n > 3: goto default;
                case Mode.Read: return default(IEnumerable<int>);
                default: goto end;
            }
            switch (a, b) { case (1, _): break; case var (x1, y1): break; }
            try { Risk(); }
            catch (IOException ex) when (ex.HResult == 5) { throw; }
            catch (FormatException) { throw new InvalidOperationException("bad", null); }
            catch { }
            finally { Done(); }
            end: i = 0;
            int Local(int z) { return z + i; }
            [Pure] static T Generic<T>(T v) where T : IKey => v;
            yield break;
        }

        void Expressions(dynamic d, string? s)
        {
            var kind = d switch
            {
                null => "null",
                int n and > 3 => $"int {n,5:D3}",
                string { Length: > 0 and var len, Chars.Length: 2 } text when len > 1 => text,
                Point(var x, 0) { Y: 1 } pt => "p",
                (1, _) => "t",
                [1, .. var rest, not null] => "l",
                [_, ..] all => "m",
                'a' or 'b' or Mode.Read => "c",
                List<int> => "g",
                { } => "obj",
                _ => throw new Exception()
            };
            if (d is not null && d is Point { X: 1 } p && d is not string && s is "a" or "b" && d is int) { }
            var len2 = s?.Trim()?.Length ?? 0;
            var chained = d?.A.B(1)?[0].C!.D<int>(x => x?.Y);
            d?.Run();
            var y = s![0..^1] + s[^1] + s[1..] + s[..2] + s[..];
            Range r = 1..2;
            var q = from x in xs
                    from int z in x.Items
                    where x.Id > 0 && z != 1
                    let w = x.Name
                    join k in keys on x.Id equals k.Id
                    join m in more on k.Id equals m.Id into ms
                    orderby w descending, x.Id
                    group x by w into g
                    where g.Count() > 1
                    select new { g.Key, Total = g.Sum(v => v.Price), d };
            Func<int, int> f = static x => x + 1;
            Func<int, int, Task<int>> h = async (int a, int b) => { await Task.Yield(); return a; };
            var del = delegate (int x) { return x; };
            Action none = delegate { };
            var lambda = [Pure] int (int x = 3, params int[] xs) => x;
            Parse p2 = (text, out result) => int.TryParse(text, out result);
            var list = new List<int> { 1, 2, 3 };
            var dict = new Dictionary<string, int>(StringComparer.Ordinal) { ["a"] = 1, { "b", 2 } };
            var user = new User { Name = "n", Tags = { "a", "b" }, Address = { City = "x" }, Age = 3 };
            User other = new("a", age: 3);
            Foo(new() { A = 1 }, new(2));
            int[] nums = { 1, 2 }; int[,] grid = new int[2, 3]; int[][] jag = new int[4][];
            var mat = new int[,] { { 1, 2 }, { 3, 4 } }; var auto = new[] { 1.5, 2e3f, .5m };
            List<int> col = [1, .. nums, 2]; HashSet<int> set = [with(capacity: 3), 1];
            var copy = user with { Name = "z", Age = 4 };
            Call(ref nums[0], out var o1, out int o2, in grid, out _, name: s);
            ref int slot = ref nums[0]; ref readonly int slot2 = ref Find(ref slot);
            var t = typeof(List<>); var t2 = (IList<int>)col; var t3 = d as string; var t4 = -(+i) & ~3;
            var str = @"verb ""x""" + """raw "q" text""" + "utf"u8 + 'c' + '\n' + $@"v {s}\" + $$"""r {{s}} {x}""";
            var big = 0xFFUL + 0b1010 + 1_000 + 3.0;
            var flag = true ? false : s == null; long def = default;
            List<int>.Enumerator en = Factory.Create<int, string>(1).First; string.Join(",", list); base.ToString(); this.Go(this);
            Select(Convert<int>);
            var tr = __makeref(i); var ty = __reftype(tr); var vv = __refvalue(tr, int);
            global::System.Console.WriteLine(nameof(List<int>));
            if (cond) { } else return;
        }

#if NET8_0_OR_GREATER && !MONO
        void Modern() => New();
#elif NET6_0
        void Middle() => Mid();
#else
        void Old() { Legacy(); }
#endif

        void Conditional()
        {
#if DEBUG
            Trace(1);
#pragma warning disable CS0168
#else
            Release(2);
#warning release
#endif
        }
    }
}
