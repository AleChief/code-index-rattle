#pragma warning disable 219, 612 /* c
 */ 
using System /* c */ ;
using System.Text // d
;
using /* e */ System.IO;
using Alias = System.Linq /* f */;

#region Types /* c
 */ 
/// <summary>A</summary>
[Serializable] // g
public /* h */ class A /* i */ : /* j */ B, // k
    IC /* l */
{
    #region a /** skipped */
    void f1() { }
    #endregion /* c */ 

    /// doc of f2
    #pragma warning disable 1 /** skipped */
    void f2() { }

#if X
    int x = 1;
#else /** doc of f3 */
    void f3() { }
#endif /** doc of f4 */
    void f4() { }

    object f5(object a, object b, object c)
    {
        var x = (T<U>) // cast
            (a).B();
        x = (T)
            ((X)a).B();
        x = (T.V)(W)
            (a).B();
        x = a ? .5 : b? /* q */ .B;
        x = new T[] { (T)(1), (T)(2) };
        x = [with(1), 2];
        (T)(1);
    }
}
#endregion /* c
 */ 
