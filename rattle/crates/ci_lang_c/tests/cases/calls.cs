using System;
using static System.Math;
using A = B.C<int>;
global using X.Y;
extern alias zz;
[assembly: Foo("x")]
namespace N.M;
/// <summary>d</summary>
// plain
/// d2
public partial class C<T> : B<T>, I where T : new()
{
    /// f
    private readonly int _a = K(1), _b;
    private static Dictionary<int, List<string>> _c = new() { [1] = K(1) };
    const string S = "a" + "b";
    public event EventHandler E = K(2);
    public event EventHandler E2 { add { K(3); } remove { K(3); } }
    public int P { get; set; } = K(4);
    public int P2 => K(5);
    public int P3 { get { return K(6); } set => K(7); }
    public int this[int i] { get { return K(8); } }
    /** d3 */
    [Attr(typeof(int), X = K(9))]
    public C(int x) : base(x) { K(11); }
    ~C() { K(12); }
    static C() => K(13);
    public static C operator +(C a, C b) { return K(14); }
    public static implicit operator int(C a) => K(15);
    void I.Foo<U>(U x) where U : class { K(16); }
    public abstract Task<int> Ab(int x);
    public async Task<(int a, string b)> As(int x = K(17)) => await K(18);
    extern static void Ex();
    delegate void D(int x);
    enum E1 { A = 1, B }
    interface I2 { void M(); int P { get; } }
    record R(int X, string Y) : Q(X);
    record struct RS(int X);
    struct St { public int X; }
    record R2 { public int Z() { return K(19); } }
}
