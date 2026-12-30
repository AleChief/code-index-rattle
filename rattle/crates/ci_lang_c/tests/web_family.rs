//! C#, PHP, Ruby и Swift. Ожидания в `cases/*.txt` напечатаны оригинальным
//! парсером (`rattle/compare/ci_lang_c/expected.py`).

mod common;

use ci_base::types::ParseResult;
use common::check;

fn parse(language: &str, source: &str) -> ParseResult {
    ci_lang_c::parse(language, source, "file").expect("язык поддержан")
}

fn has_call(result: &ParseResult, caller: &str, callee: &str) -> bool {
    result
        .calls
        .iter()
        .any(|c| c.caller == caller && c.callee == callee)
}

fn has_function(result: &ParseResult, name: &str) -> bool {
    result.functions.iter().any(|f| f.name == name)
}

fn has_qualified(result: &ParseResult, name: &str) -> bool {
    result
        .functions
        .iter()
        .any(|f| f.qualified_name.as_deref() == Some(name))
}

fn has_class(result: &ParseResult, name: &str) -> bool {
    result.classes.iter().any(|c| c.name == name)
}

fn has_module(result: &ParseResult, kind: &str, module: &str) -> bool {
    result
        .imports
        .iter()
        .any(|i| i.kind == kind && i.module.as_deref() == Some(module))
}

#[test]
fn csharp_matches_the_original() {
    check(
        "csharp",
        "members.cs",
        include_str!("cases/members.cs"),
        include_str!("cases/members.cs.txt"),
    );
    check(
        "csharp",
        "names.cs",
        include_str!("cases/names.cs"),
        include_str!("cases/names.cs.txt"),
    );
    check(
        "csharp",
        "calls.cs",
        include_str!("cases/calls.cs"),
        include_str!("cases/calls.cs.txt"),
    );
    check(
        "csharp",
        "comments.cs",
        include_str!("cases/comments.cs"),
        include_str!("cases/comments.cs.txt"),
    );
}

#[test]
fn php_matches_the_original() {
    check(
        "php",
        "mixed.php",
        include_str!("cases/mixed.php"),
        include_str!("cases/mixed.php.txt"),
    );
    check(
        "php",
        "calls.php",
        include_str!("cases/calls.php"),
        include_str!("cases/calls.php.txt"),
    );
    check(
        "php",
        "comments.php",
        include_str!("cases/comments.php"),
        include_str!("cases/comments.php.txt"),
    );
}

#[test]
fn ruby_matches_the_original() {
    check(
        "ruby",
        "base.rb",
        include_str!("cases/base.rb"),
        include_str!("cases/base.rb.txt"),
    );
    check(
        "ruby",
        "calls.rb",
        include_str!("cases/calls.rb"),
        include_str!("cases/calls.rb.txt"),
    );
    check(
        "ruby",
        "comments.rb",
        include_str!("cases/comments.rb"),
        include_str!("cases/comments.rb.txt"),
    );
}

#[test]
fn swift_matches_the_original() {
    check(
        "swift",
        "members.swift",
        include_str!("cases/members.swift"),
        include_str!("cases/members.swift.txt"),
    );
    check(
        "swift",
        "calls.swift",
        include_str!("cases/calls.swift"),
        include_str!("cases/calls.swift.txt"),
    );
    check(
        "swift",
        "patterns.swift",
        include_str!("cases/patterns.swift"),
        include_str!("cases/patterns.swift.txt"),
    );
    check(
        "swift",
        "operators.swift",
        include_str!("cases/operators.swift"),
        include_str!("cases/operators.swift.txt"),
    );
    check(
        "swift",
        "comments.swift",
        include_str!("cases/comments.swift"),
        include_str!("cases/comments.swift.txt"),
    );
}

// Дальше — тесты из parser/{c_sharp,php,ruby,swift}.rs оригинала.

#[test]
fn original_csharp_cases() {
    let source = "\nnamespace App.Core\n{\n    /// <summary>Сервис заказов.</summary>\n    public class OrderService : BaseService, IOrderService\n    {\n        public int Total { get; set; }\n\n        public OrderService(IRepo repo) { _repo = repo; }\n\n        public async Task<int> CalculateAsync(int id)\n        {\n            var order = _repo.Find(id);\n            return Sum(order);\n        }\n    }\n}\n";
    let result = parse("csharp", source);
    assert_eq!(result.classes.len(), 1);
    assert_eq!(result.classes[0].name, "OrderService");
    assert!(result.classes[0].docstring.is_some());
    assert!(
        result.classes[0]
            .bases
            .as_deref()
            .unwrap_or("")
            .contains("IOrderService")
    );
    assert!(
        result
            .functions
            .iter()
            .any(|f| f.name == "CalculateAsync" && f.is_async)
    );
    assert!(has_qualified(&result, "OrderService.OrderService"));

    let source =
        "\nclass C {\n    void Run() {\n        Helper.Log(\"x\");\n        Process();\n    }\n}\n";
    let result = parse("csharp", source);
    assert!(has_call(&result, "Run", "Log"));
    assert!(has_call(&result, "Run", "Process"));

    let result = parse("csharp", "\nusing System.Text;\nusing Alias = Foo.Bar;\n");
    assert!(
        result
            .imports
            .iter()
            .any(|i| i.module.as_deref() == Some("System.Text"))
    );
    assert!(
        result
            .imports
            .iter()
            .any(|i| i.alias.as_deref() == Some("Alias"))
    );

    let source = "\ninterface IFoo { void Do(); }\nstruct Point { public int X; }\nenum Color { Red, Green }\n";
    let result = parse("csharp", source);
    assert!(
        has_class(&result, "IFoo") && has_class(&result, "Point") && has_class(&result, "Color")
    );
    assert!(result.variables.iter().any(|v| v.name == "X"));
}

#[test]
fn original_php_cases() {
    let source = "<?php\n/** Приветствие. */\nfunction hello(string $name): string {\n    return \"Hello, {$name}!\";\n}\n";
    let result = parse("php", source);
    assert_eq!(result.functions.len(), 1);
    assert_eq!(result.functions[0].name, "hello");
    assert!(result.functions[0].docstring.is_some());
    assert!(!result.functions[0].is_async);

    let source = "<?php\nclass MyClass extends Base {\n    public function methodOne() {\n        return 1;\n    }\n    private function methodTwo($x) {\n        return $x * 2;\n    }\n}\n";
    let result = parse("php", source);
    assert_eq!(result.classes.len(), 1);
    assert_eq!(result.classes[0].name, "MyClass");
    assert_eq!(result.functions.len(), 2);
    assert_eq!(
        result.functions[0].qualified_name.as_deref(),
        Some("MyClass::methodOne")
    );
    assert_eq!(
        result.functions[1].qualified_name.as_deref(),
        Some("MyClass::methodTwo")
    );

    let source = "<?php\ninterface Runnable {\n    public function run();\n}\ntrait Loggable {\n    public function log($msg) {}\n}\n";
    let result = parse("php", source);
    assert_eq!(result.classes.len(), 2);
    assert!(has_class(&result, "Runnable") && has_class(&result, "Loggable"));

    let source = "<?php\nuse enterego\\EnteregoUser;\nuse Bitrix\\Main\\Loader as BxLoader;\n";
    let result = parse("php", source);
    assert!(has_module(&result, "use", "enterego\\EnteregoUser"));
    assert!(
        result
            .imports
            .iter()
            .any(|i| i.alias.as_deref() == Some("BxLoader"))
    );

    let source = "<?php\nfunction process() {\n    $data = fetchData();\n    $result = transform($data);\n    save($result);\n}\nprint_r(\"done\");\n";
    let result = parse("php", source);
    assert!(has_call(&result, "process", "fetchData"));
    assert!(has_call(&result, "process", "transform"));
    assert!(has_call(&result, "process", "save"));
    assert!(has_call(&result, "<module>", "print_r"));

    let result = parse(
        "php",
        "<?php\nfunction run() {\n    $obj->doWork();\n    Helper::staticCall();\n}\n",
    );
    assert!(has_call(&result, "run", "doWork") && has_call(&result, "run", "staticCall"));

    let source = "<?php\nfunction header() { return \"h\"; }\n?>\n<div>Some HTML</div>\n<?php\nfunction footer() { return \"f\"; }\n";
    let result = parse("php", source);
    assert!(has_function(&result, "header") && has_function(&result, "footer"));
}

#[test]
fn original_ruby_cases() {
    let source = "\n# Сервис заказов.\nclass OrderService < BaseService\n  def initialize(repo)\n    @repo = repo\n  end\n\n  def self.build\n    new(Repo.new)\n  end\nend\n";
    let result = parse("ruby", source);
    assert_eq!(result.classes.len(), 1);
    assert_eq!(result.classes[0].name, "OrderService");
    assert!(result.classes[0].docstring.is_some());
    assert!(
        result.classes[0]
            .bases
            .as_deref()
            .unwrap_or("")
            .contains("BaseService")
    );
    assert!(has_qualified(&result, "OrderService#initialize"));
    assert!(has_qualified(&result, "OrderService.build"));

    let source = "\nmodule Utils\n  def self.run\n    prepare()\n    bare_call\n    puts \"done\"\n  end\nend\n\nUtils.run\n";
    let result = parse("ruby", source);
    assert!(has_class(&result, "Utils"));
    assert!(has_call(&result, "run", "prepare") && has_call(&result, "run", "puts"));
    // Без скобок и аргументов вызов неотличим от чтения переменной.
    assert!(!result.calls.iter().any(|c| c.callee == "bare_call"));
    assert!(has_call(&result, "<module>", "run"));

    let result = parse(
        "ruby",
        "\nrequire 'json'\nrequire_relative \"../lib/helper\"\n",
    );
    assert!(has_module(&result, "require", "json"));
    assert!(has_module(&result, "require_relative", "../lib/helper"));
    assert!(!result.calls.iter().any(|c| c.callee == "require"));

    let result = parse(
        "ruby",
        "\nMAX_RETRIES = 5\n\ndef retry_count\n  local = 1\n  MAX_RETRIES\nend\n",
    );
    assert!(result.variables.iter().any(|v| v.name == "MAX_RETRIES"));
    assert!(!result.variables.iter().any(|v| v.name == "local"));
    assert!(has_function(&result, "retry_count"));
}

#[test]
fn original_swift_cases() {
    let source = "\nimport Foundation\n\n/// Сервис заказов.\nclass OrderService: BaseService, Reloadable {\n    init(repo: Repo) {\n        self.repo = repo\n    }\n\n    func calculate(id: Int, retries: Int = 3) -> Int {\n        let order = repo.find(id)\n        return sum(order)\n    }\n}\n";
    let result = parse("swift", source);
    assert_eq!(result.classes.len(), 1);
    assert_eq!(result.classes[0].name, "OrderService");
    assert!(result.classes[0].docstring.is_some());
    assert!(
        result.classes[0]
            .bases
            .as_deref()
            .unwrap_or("")
            .contains("Reloadable")
    );
    assert!(has_function(&result, "init"));
    assert!(has_module(&result, "import", "Foundation"));
    let calc = result
        .functions
        .iter()
        .find(|f| f.name == "calculate")
        .expect("метод calculate должен быть найден");
    assert_eq!(
        calc.qualified_name.as_deref(),
        Some("OrderService.calculate")
    );
    assert!(calc.args.as_deref().unwrap_or("").contains("retries"));
    assert_eq!(calc.return_type.as_deref(), Some("Int"));

    let result = parse(
        "swift",
        "\nfunc run() {\n    Logger.log(\"x\")\n    process()\n}\n",
    );
    assert!(has_call(&result, "run", "log") && has_call(&result, "run", "process"));

    let source = "\nstruct Point {\n    var x: Int\n}\n\nenum Color {\n    case red\n}\n\nprotocol Runnable {\n    func run()\n}\n";
    let result = parse("swift", source);
    assert!(
        has_class(&result, "Point")
            && has_class(&result, "Color")
            && has_class(&result, "Runnable")
    );
    assert!(has_qualified(&result, "Runnable.run"));

    let result = parse(
        "swift",
        "\nlet maxRetries = 5\n\nfunc retryCount() -> Int {\n    let local = 1\n    return maxRetries\n}\n",
    );
    assert!(result.variables.iter().any(|v| v.name == "maxRetries"));
    assert!(!result.variables.iter().any(|v| v.name == "local"));
    assert!(has_function(&result, "retryCount"));
}

/// С CRLF ничего не теряется после многострочной строки с переносом через `\`.
#[test]
fn original_swift_crlf_case() {
    let source = "public func before() -> Int { return 1 }\npublic func makeMsg(_ x: Int) -> String {\n    let s = \"\"\"\n        Value (\\(x)) is more than allowed \\\n        and the text continues here.\n        \"\"\"\n    return s\n}\npublic func after() -> Int { return 2 }\n";
    let crlf = source.replace('\n', "\r\n");
    for text in [source, crlf.as_str()] {
        let result = parse("swift", text);
        assert!(
            has_function(&result, "before")
                && has_function(&result, "makeMsg")
                && has_function(&result, "after")
        );
    }
}

/// Намеренное отличие: `sending Value` оригинал обрезает до `sending`. Тип `Net::Kind` полный у обоих.
#[test]
fn swift_modern_types_are_complete() {
    let source = "func run(_ body: sending @escaping (Int) async -> sending Value, as kind: Net::Kind) -> sending Value { }\n";
    let result = parse("swift", source);
    assert_eq!(
        result.functions[0].args.as_deref(),
        Some("(_ body: sending @escaping (Int) async -> sending Value, as kind: Net::Kind)")
    );
    assert_eq!(
        result.functions[0].return_type.as_deref(),
        Some("sending Value")
    );
}

/// Группа `use Foo\{A, B as C}` раскладывается на отдельные импорты (#237).
#[test]
fn php_grouped_use() {
    let result = parse(
        "php",
        "<?php\nuse Foo\\{Bar, Baz as Q, Sub\\Deep};\nuse function Foo\\{one, two};\nuse A\\B, C\\D as E;\nuse G\\{function f, const C, H,};\nuse \\Lead\\{X};\n",
    );
    let imports: Vec<(&str, &str, usize)> = result
        .imports
        .iter()
        .map(|i| {
            (
                i.module.as_deref().unwrap_or(""),
                i.alias.as_deref().unwrap_or(""),
                i.line,
            )
        })
        .collect();
    assert_eq!(
        imports,
        [
            ("Foo\\Bar", "", 2),
            ("Foo\\Baz", "Q", 2),
            ("Foo\\Sub\\Deep", "", 2),
            ("Foo\\one", "", 3),
            ("Foo\\two", "", 3),
            ("A\\B", "", 4),
            ("C\\D", "E", 4),
            ("G\\f", "", 5),
            ("G\\C", "", 5),
            ("G\\H", "", 5),
            ("\\Lead\\X", "", 6),
        ]
    );
}

/// Вызовы в инициализаторе поля попадают в граф (#248).
#[test]
fn csharp_field_initializer_calls() {
    let result = parse(
        "csharp",
        "class G {\n    int size = Load(), rest = Other(Load());\n    static readonly Action Task = () => Run();\n    Action two = () => { int Inner() { return Deep(); } Inner(); };\n    [Tag(1)] int plain;\n}\n",
    );
    let calls: Vec<(&str, &str)> = result
        .calls
        .iter()
        .map(|c| (c.caller.as_str(), c.callee.as_str()))
        .collect();
    assert_eq!(
        calls,
        [
            ("<module>", "Load"),
            ("<module>", "Other"),
            ("<module>", "Load"),
            ("<module>", "Run"),
            ("Inner", "Deep"),
            ("<module>", "Inner"),
        ]
    );
    assert!(has_qualified(&result, "G.Inner"));
    let variables: Vec<&str> = result.variables.iter().map(|v| v.name.as_str()).collect();
    assert_eq!(variables, ["size", "rest", "Task", "two", "plain"]);
}

/// `class << self` — не класс, его методы принадлежат внешнему классу (#249).
#[test]
fn ruby_singleton_class_of_self() {
    let result = parse(
        "ruby",
        "
class Account
  class << self
    def make; build(1); end

    class Inner
      def work; end
    end

    private

    def hidden; end
  end

  def self.build(x); end
  def run; end
end

class << self
  def top; end
end

class << other
  def extra; end
end
",
    );
    let classes: Vec<&str> = result.classes.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(classes, ["Account", "Inner", "other"]);
    let functions: Vec<&str> = result
        .functions
        .iter()
        .map(|f| f.qualified_name.as_deref().unwrap_or(f.name.as_str()))
        .collect();
    assert_eq!(
        functions,
        [
            "Account.make",
            "Inner#work",
            "Account.hidden",
            "Account.build",
            "Account#run",
            "top",
            "other#extra",
        ]
    );
    assert!(has_call(&result, "make", "build"));
}
