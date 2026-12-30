TEST(Suite, Name) {
  EXPECT_EQ(1, f(2));
  EXPECT_EXIT({ a(); b(); }, code(1), "x");
}
