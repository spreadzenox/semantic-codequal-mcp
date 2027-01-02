//! Small projects, one trap each: the target of the call written last in `main.rb`.
use sci_resolve::{declarations, read, Project};
use sci_uast::Role;

/// Just enough of the core, in the language of its real signatures.
const CORE: &str = "
class BasicObject
  def initialize: () -> void
end
module Kernel
  def self?.puts: (*untyped) -> nil
  def nil?: () -> bool
  def class: () -> Class
  def to_s: () -> String
  def tap: () { (self) -> void } -> self
  def send: (Symbol, *untyped) -> untyped
end
class Object < BasicObject
  include Kernel
end
class Module
  def attr_reader: (*Symbol) -> untyped
end
class Class < Module
  def new: () -> untyped
end
class NilClass
  def nil?: () -> true
end
class Symbol
end
class String
  def upcase: () -> String
  def to_s: () -> String
  def split: (?String) -> Array[String]
end
class Integer
  def +: (Integer) -> Integer
  def times: () { (Integer) -> void } -> self
end
class Proc
  def call: (*untyped) -> untyped
end
module Enumerable[T]
  def map: [U] () { (T) -> U } -> Array[U]
         | () -> untyped
  def each_with_index: () { (T, Integer) -> void } -> self
  def inject: [A] (A) { (A, T) -> A } -> A
end
class Array[T]
  include Enumerable[T]
  def each: () { (T) -> void } -> self
  def first: () -> T
           | (Integer) -> Array[T]
end
class Hash[K, V]
  include Enumerable[[K, V]]
  def each: () { ([K, V]) -> void } -> self
  def fetch: (K) -> V
end
class Struct
  def self.new: (*Symbol) -> untyped
end
class RSpec::Core::ExampleGroup
  def self.it: () { () [self: instance] -> void } -> void
  def self.let: (Symbol) { () [self: instance] -> void } -> void
end
module DSL
  def setup: () { () [self: instance] -> void } -> void
end
";

const SHAPES: &str = "
class Shape
  attr_reader :side
  attr_accessor :next_one
  def initialize(side) = @side = side
  def area = 0
  def twin = self
  def self.make(*args) = new(*args)
  alias surface area
end
class Square < Shape
  def area = side
end
";

fn last_call(files: &[(&str, &str)]) -> String {
    let mut ends = Vec::new();
    let mut units = vec![declarations("core.rbs", CORE).expect("signatures")];
    for (path, source) in files {
        if let Some(unit) = declarations(path, source) {
            units.push(unit);
            continue;
        }
        let tree = sci_langs::read(path, source).expect("an adapter");
        let unit = read(&tree, source, path, "", false);
        if path.ends_with("main.rb") {
            // Where the name of each call ends.
            ends = unit
                .calls
                .iter()
                .map(|c| tree.node(tree.child(c.node, Role::Callee).unwrap_or(c.node)).end)
                .collect();
        }
        units.push(unit);
    }
    let mut p = Project::new(units);
    let answers = p.resolve();
    let main = files.iter().position(|f| f.0.ends_with("main.rb")).expect("main.rb") + 1;
    let last = (0..ends.len()).max_by_key(|i| ends[*i]).expect("a call");
    p.name(&answers[main][last].target)
}

#[track_caller]
fn check(main: &str, expected: &str) {
    assert_eq!(last_call(&[("shapes.rb", SHAPES), ("main.rb", main)]), expected, "{main}");
}

#[test]
fn receivers() {
    for (main, expected) in [
        ("Shape.new(1)", "Shape.initialize"),
        ("Square.new(1).area", "Square.area"),
        ("Square.new(1).twin.area", "Square.area"),
        ("Square.make(2).area", "Square.area"),
        ("Square.new(1).surface", "Square.area"),
        ("Square.new(1).side", "Shape.side"),
        ("x = 1\nx = Square.new(1)\nx.area", "Square.area"),
        // One family of classes has an area; two have a `go`.
        ("def f(x)\n  x.area\nend", "Shape.area"),
        ("class A\n def go = 1\nend\nclass B\n def go = 2\nend\ndef f(x)\n  x.go\nend", "? Parameter"),
        // An explicit receiver never reaches a top-level `def`, even the only one.
        ("def go = 1\ndef f(x)\n  x.go\nend", "? Parameter"),
        ("class A\n def go = 1\n def stay = 1\nend\nclass B\n def go = 2\nend\ndef f(x)\n  x.stay\n  x.go\nend", "A.go"),
        ("f(Square.new(1))\ndef f(x)\n  x.area\nend", "Square.area"),
        ("def f(x)\n  if x.is_a?(Shape)\n    x.area\n  end\nend\n", "Shape.area"),
        ("def f(x)\n  case x\n  when Shape then x.area\n  end\nend", "Shape.area"),
        // Whatever it is, it is an object.
        ("def f(x)\n  x.nil?\nend", "Kernel.nil?"),
        // Too many classes say it their own way.
        ("class A\n def to_s = ''\nend\ndef f(x)\n  x.to_s\nend", "? Parameter"),
        ("def f(x)\n  x.to_s.upcase\nend", "String.upcase"),
        ("Square.new(1).class.make(1)", "Shape.make"),
        ("Square.new(1).tap { |s| s.side }.twin", "Shape.twin"),
        ("Unknown::Thing.new.go", "Unknown.Thing.go"),
        ("a = Shape.new(1)\na.next_one = Square.new(1)\na.next_one.area", "Square.area"),
    ] {
        check(main, expected);
    }
}

#[test]
fn a_bare_name_is_a_variable_or_a_call() {
    for (main, expected) in [
        ("def go = 1\ngo", "go"),
        ("def go = 1\ngo = 2\nputs go", "Kernel.puts"),
        // A `def` does not see the variables around it.
        ("go = 2\ndef go = 1\ndef f\n  go\nend", "go"),
        ("class A\n  def go = 1\n  def f\n    [1].each { go }\n  end\nend", "A.go"),
        ("module M\n  def helper = 1\nend\nclass A\n  include M\n  def f = helper\nend", "M.helper"),
        // A module relies on who includes it.
        ("class A\n  include M\n  def helper = 1\nend\nmodule M\n  def f = helper\nend", "A.helper"),
        ("module M\n  module ClassMethods\n    def setting = 1\n  end\nend\nclass A\n  include M\n  setting\nend", "M.ClassMethods.setting"),
        ("class A\n  class << self\n    attr_accessor :config\n  end\n  def f = self.class.config\nend", "A.config"),
        ("class A < Shape\n  def area = super\nend", "Shape.area"),
    ] {
        check(main, expected);
    }
}

#[test]
fn constants_and_classes_that_add_up() {
    for (main, expected) in [
        ("module M\n  class Shape\n    def area = 2\n  end\n  def self.f = Shape.new.area\nend", "M.Shape.area"),
        ("module M\n  def self.f = Shape.new(1).area\nend", "Shape.area"),
        ("class Shape\n  def more = 1\nend\nSquare.new(1).more", "Shape.more"),
        ("module M\n  Square.class_eval { def big = 1 }\n  def self.f = Square.new(1).area\nend", "Square.area"),
        ("class String\n  def shout = upcase\nend\n'a'.shout", "String.shout"),
        ("P = Struct.new(:x, :y) do\n  def far = 1\nend\nP.new(1, 2).far", "P.far"),
        ("P = Struct.new(:x)\nP.new(Square.new(1)).x.area", "Square.area"),
        ("class Meta\n  define_method(:go) { 1 }\nend\nMeta.new.go", "Meta.go"),
        ("ALL = [Square.new(1)].freeze\ndef f = ALL.first.area\nf", "f"),
    ] {
        check(main, expected);
    }
}

#[test]
fn blocks() {
    for (main, expected) in [
        ("[Square.new(1)].each { |s| s.area }", "Square.area"),
        ("[Square.new(1)].each { _1.area }", "Square.area"),
        ("[Square.new(1)].map(&:twin).first.area", "Square.area"),
        ("[1].map { Square.new(1) }.first.area", "Square.area"),
        ("{ a: Square.new(1) }.each { |k, v| v.area }", "Square.area"),
        ("[Square.new(1)].each_with_index { |s, i| i.times { } }", "Integer.times"),
        ("def each_shape\n  yield Square.new(1)\nend\neach_shape { |s| s.area }", "Square.area"),
        ("def each_shape\n  yield Square.new(1)\nend\ndef pass(&b) = each_shape(&b)\npass { |s| s.area }", "Square.area"),
        // The block runs on somebody else.
        ("class Conf\n  def port(n) = 1\n  def self.build(&b) = new.instance_eval(&b)\nend\nConf.build { port 1 }", "Conf.port"),
        ("class T\n  extend DSL\n  setup { @a = Square.new(1) }\n  def go = @a.area\nend", "Square.area"),
        ("f = ->(x) { Square.new(1) }\nf.(1).area", "Square.area"),
    ] {
        check(main, expected);
    }
}

#[test]
fn groups_of_tests() {
    let main = "describe Square do\n  let(:shape) { described_class.new(1) }\n  context 'big' do\n    it { shape.area }\n  end\nend";
    assert_eq!(last_call(&[("shapes.rb", SHAPES), ("spec/main.rb", main)]), "Square.area");
    // A word of the project that opens the group.
    let main = "def describe_shape(&b)\n  RSpec.describe 'x' do\n    let(:shape) { Square.new(1) }\n    instance_eval(&b)\n  end\nend\ndescribe_shape do\n  let(:other) { 1 }\n  it { shape.area }\nend";
    assert_eq!(last_call(&[("shapes.rb", SHAPES), ("spec/main.rb", main)]), "Square.area");
    let main = "RSpec.configure do |config|\n  config.include Help\nend\nmodule Help\n  def shape = Square.new(1)\nend\ndescribe 'x' do\n  it { shape.area }\nend";
    assert_eq!(last_call(&[("shapes.rb", SHAPES), ("spec/main.rb", main)]), "Square.area");
    let main = "module M\n  describe Square do\n    let(:shape) { Square.new(1) }\n    it { shape.area }\n  end\nend";
    assert_eq!(last_call(&[("shapes.rb", SHAPES), ("spec/main.rb", main)]), "Square.area");
}

#[test]
fn methods_no_def_wrote() {
    for (path, main, expected) in [
        ("main.rb", "module M\n  def self.included(base)\n    base.class_eval do\n      attr_accessor :size\n    end\n  end\nend\nclass A\n  include M\nend\nA.new.size", "M.size"),
        ("main.rb", "class A\n  config_param :path, :string\n  def f = path.upcase\nend", "String.upcase"),
        ("main.rb", "class A\n  %w[get post].each { |v| define_method(\"do_#{v}\") { } }\nend\nA.new.do_post", "A.do_post"),
        ("main.rb", "class A\n  ALL = %i[a b].freeze + %i[c]\n  ALL.each { |v| class_eval \"def #{v}?; end\" }\nend\nA.new.c?", "A.c?"),
        ("main.rb", "class A\n  enum :state, { on: 0, off: 1 }\nend\nA.new.on?", "A.on?"),
        ("resources/main.rb", "provides :disk\nproperty :size, Integer\naction :create do\n  new_resource.size\nend", "Chef.Resource.Disk.size"),
    ] {
        assert_eq!(last_call(&[(path, main)]), expected, "{main}");
    }
    // `use` takes the properties of a partial.
    let main = "provides :disk\nuse '_partial/_common'\naction :create do\n  new_resource.region\nend";
    let files = [("resources/_partial/_common.rb", "property :region, String"), ("resources/main.rb", main)];
    assert_eq!(last_call(&files), "Chef.Resource.Common.region");
    let routes = "Rails.application.routes.draw do\n  namespace :api do\n    resources :users do\n      get :avatar, on: :member\n      resource :card\n    end\n  end\nend";
    for name in ["api_users_path", "edit_api_user_url", "avatar_api_user_path", "new_api_user_card_path"] {
        let main = format!("def f(x)\n  x.{name}\nend");
        let found = last_call(&[("config/routes.rb", routes), ("main.rb", &main)]);
        assert_eq!(found, format!("ActionDispatch.Routing.Helpers.{name}"));
    }
}

#[test]
fn promises_kept_by_overrides() {
    // Nothing is said of what `each_shape` of `Quiet` hands over: its base says it.
    let sig = "class Loud\n  def each_shape: () { (String) -> void } -> String\n  def low: () -> 0\nend\nclass Quiet < Loud\n  def each_shape: (*untyped) ?{ (untyped) -> untyped } -> untyped\nend\n";
    for main in ["Quiet.new.each_shape { |s| s.upcase }", "Quiet.new.each_shape.upcase"] {
        assert_eq!(last_call(&[("gem.rbs", sig), ("main.rb", main)]), "String.upcase", "{main}");
    }
}

#[test]
fn fixtures() {
    let sig = "module ActiveRecord\n  class Base\n  end\n  module TestFixtures\n    def active_record_fixture_accessor: (*untyped) -> untyped\n  end\nend\nclass TestCase\n  include ActiveRecord::TestFixtures\nend\n";
    let main = "class User < ActiveRecord::Base\n  def mail = 1\nend\nclass UserTest < TestCase\n  def test_mail\n    users(:ben).mail\n  end\nend";
    assert_eq!(last_call(&[("gem.rbs", sig), ("main.rb", main)]), "User.mail");
}

#[test]
fn a_finder_on_a_model_gives_the_model() {
    let models = "class MerchPacket < ActiveRecord::Base\n  def pending? = true\nend\nclass SpecialPacket < MerchPacket\nend\n";
    for (main, expected) in [
        ("packet = MerchPacket.find(1)\npacket.pending?", "MerchPacket.pending?"),
        ("packet = MerchPacket.where(state: 1).first\npacket.pending?", "MerchPacket.pending?"),
        ("packet = SpecialPacket.find(1)\npacket.pending?", "MerchPacket.pending?"),
    ] {
        assert_eq!(last_call(&[("models.rb", models), ("main.rb", main)]), expected, "{main}");
    }
    // The class answers `find` itself: what it gives is not a packet.
    let own = "class MerchPacket < ActiveRecord::Base\n  def self.find(x) = \"found\"\n  def pending? = true\nend\nclass OtherPacket < ActiveRecord::Base\n  def pending? = true\nend\n";
    let found = last_call(&[("models.rb", own), ("main.rb", "packet = MerchPacket.find(1)\npacket.pending?")]);
    assert!(found.starts_with('?'), "{found}");
}

#[test]
fn include_as_an_argument_is_no_mixin() {
    let gem = "class Matcher\nend\nclass Text\n  def go: () -> untyped\nend\nclass Object\n  def go: () -> untyped\nend\n";
    let main = "class T\n  def test\n    check include(Text)\n  end\n  check include(Text)\nend\nT.new.go";
    assert_eq!(last_call(&[("gem.rbs", gem), ("main.rb", main)]), "Object.go");
}

#[test]
fn a_module_taken_for_a_class() {
    let extra = "class ::Matchers\n  def be_odd: () -> untyped\nend\n";
    let gem = "module Matchers\nend\nmodule Memo\n  def should: () -> untyped\nend\nclass BasicObject\n  def should: () -> untyped\nend\nclass Object < BasicObject\nend\nclass Group\n  include Memo\n  include Matchers\nend\n";
    let main = "class T < Group\n  def test = should\nend";
    assert_eq!(last_call(&[("a.rbs", extra), ("gem.rbs", gem), ("main.rb", main)]), "Memo.should");
}

#[test]
fn definitions_that_need_themselves_end() {
    for main in [
        "def f = f\nf.x",
        "class A < A\nend\nA.new.x",
        "module M\n  include M\nend\nclass A\n  include M\n  def x = y\n  alias y x\n  alias x y\nend\nA.new.x",
        "x = x.y\nx.z",
        "class A < B\nend\nclass B < A\nend\nA.new.go",
        "def a(&b) = b(&b)\na { a { a } }",
    ] {
        last_call(&[("main.rb", main)]);
    }
}

#[test]
fn modules_that_include_each_other_end() {
    let module = |i: usize| format!("module M{i}\n{}  def f{i} = 1\nend\n", (0..10).filter(|j| *j != i).map(|j| format!("  include M{j}\n")).collect::<String>());
    let all: String = (0..10).map(module).collect();
    check(&format!("{all}class A\n  include M1\n  def f\n    g\n    f9\n  end\nend"), "M9.f9");
}

/// Two names that stand for each other, once in a library and once in the project.
#[test]
fn aliases_that_cross_end() {
    let core = "class Hash\n  def has_key?: (untyped) -> bool\n  alias key? has_key?\nend\n";
    let main = |more: &str| format!("module Loose\n  def soft\n    self.key?(1)\n  end\nend\nclass Hash\n  include Loose\n  class Odd < Hash\n    include Loose\n  end\nend\nclass Soft\n  include Loose\n  alias has_key? key?\nend\n{more}");
    last_call(&[("core.rbs", core), ("main.rb", &main(""))]);
    // Eight names in a circle, in twenty classes.
    let circle: String = (0..8).map(|i| format!("  alias n{i} n{}\n", (i + 1) % 8)).collect();
    let heirs: String = (0..20).map(|i| format!("class S{i}\n  include Loose\n{circle}end\n")).collect();
    last_call(&[("core.rbs", core), ("main.rb", &main(&format!("{heirs}module Loose\n  def all = self.n0\nend\n")))]);
}
