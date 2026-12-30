[assembly: A()]
#region Q
[assembly: B(typeof(X))]
#endregion
namespace N
{
    /// doc
#if X
    [Ser]
#endif
    public class C {
        #region R
        private global::System.Guid _id;
        #endregion
#if X
        /// doc
        [Ser]
#endif
        public void F() {
            foreach (var (a, b) in K(1)) { }
            var (c, d) = K(2);
            var x = q is { } j ? s.G(j) : s.G();
            var y = m.H().I(1, 2) is var t && K(3);
            var z = (ISnap (IEnt e) => K(4));
            var w = v switch { Foo(int a, var b) => 2, Foo() => 3 };
            checked { K(5); }
            unsafe { K(6); }
            if (q is { X: 1 }) { K(7); }
        }
    }
    enum E { [M(V = "1")] A = K(1), [M] B }
    public ref struct R { public int X; }
}
