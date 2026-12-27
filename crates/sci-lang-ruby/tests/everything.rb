#!/usr/bin/env ruby
# frozen_string_literal: true

=begin
A block comment.
=end
require "json"
require "active_support/core_ext"
require_relative "../lib/thing"
require_relative "sibling"
require File.join(ROOT, "computed")

BEGIN { start }
END { finish }

module Shapes::Flat
  LIMIT = 1_000
  Point = Struct.new(:x, :y, keyword_init: true) do
    def norm = Math.sqrt(x**2 + y**2)
  end

  class Shape < Base::Thing
    include Comparable
    attr_accessor :side, :name
    attr_reader(*NAMES)
    alias size side
    alias_method :width, :side
    alias :old= :side=
    undef foo, :bar, baz?, ==

    @@count = 0
    @registry ||= {}

    class << self
      attr_writer :pool

      def build(*args, **opts, &block)
        new(*args, **opts, &block)
      end

      private

      def hidden(...) = build(...)
    end

    def initialize(side, name = "x", *rest, key:, other: 2, **nil)
      super()
      @side, (@name, *@tail), last = side, rest
      @@count += 1
    end

    def self.create(*, **, &)
      build(*, **, &)
    end

    def Shape.other; end

    def <=>(other) = side <=> other.side
    def [](index) = @parts[index]
    def []=(index, value)
      @parts[index] = value
    end
    def -@ = self.class.new(-side)
    def side=(value)
      @side = value
    end
    def empty? = false
    def class; super; end
    def `(command) = command

    private def secret; super; end

    protected

    def close!
      yield
      yield self, 1, key: 2
      super do |x| x end
    end
  end
end

class << object
  def single = 1
end

def meta
  class << self; self; end
end

def flow(xs, y = nil)
  total = count = 0
  for i, (k, *v) in xs.each_with_index do
    next if k.nil? or not v
    break unless i < 3
    redo if again
    total += -k * +v / 2 % 3 << 1 | ~i & 5 ^ 6 >> 1
  end
  while (line = gets) do total -= 1 end
  until total.zero?
    total /= 2
  end
  begin
    total **= 2
    total <<= 1
    total >>= 1
    total &= 3
    total |= 4
    total ^= 5
    total %= 6
    total *= 7
    y &&= y.next
  end while total < 10
  total += 1 until total > 20
  return total, count if defined?(total) && defined? count
  if y then a elsif total then b else c end
  unless y
    a
  else
    b
  end
  value = if y then 1 else 2 end
  value = unless y
    prepare
    1
  end
  value = (y ? 1 : 2)
  value = case y when 1 then 2 else 3 end
  (a; b)
  ()
  loop { break 1, 2 }
  xs.each { next 3 }
  a and b or c
  a && b || !c
  a == b; a != b; a === b; a =~ b; a !~ b; a <= b; a >= b
rescue KeyError, Pkg::Error, *others => @error
  retry
rescue => e
  raise
rescue Oops
else
  ok
ensure
  close
end

def calls(xs)
  puts
  puts "a", b
  obj.run a, key: 1, "str" => 2, :sym => 3, "quoted": 4, a:
  obj.run(a, 1 => 2, **opts)
  obj&.run&.stop!
  obj::run(1)
  callback.(1)
  callback.call 1
  xs.map(&:name).select(&block)
  xs.map { |x| x + 1 }.each_with_object({}) do |(a, (b, *c)), memo; tmp, other|
    memo[a] = b
  rescue
    tmp = c
  end
  xs.map { _1 + _2 }
  xs.map { it * 2 }
  xs.map do
    it.name
  end
  foo x do |y| y end
  foo[1] = foo[1..], foo[..2], foo[1...2], foo[-1], foo[1, 2], foo[key: 1]
  foo.bar ||= 1
  foo.bar += 1
  a, b = b, a
  a, = xs
  *a, b = *xs, 1
  a = *xs
  raise ArgumentError, "bad" unless a
  raise ArgumentError.new("bad"), cause: nil
  fail "bad"
  lambda { |x| x }
  add = ->(x, y = 1, *z, k:, **o, &b) { x + y }
  nop = -> {}
  one = -> x do x end
  $stdout.puts $1, $!
  Integer("1") rescue nil
  value = Integer("1") rescue 0
  exit!
  catch(:done) { throw :done }
  p(*xs, **{ a: 1 })
  private_constant :X
  ::Top::Level.new
end

def literals
  [1, 0x1f, 0b1, 1_0, 1.5, 1e3, 3r, 2i, ?a, nil, true, false, self, __FILE__, __LINE__, __method__]
  ["a" "b #{c}" 'd', :sym, :"quoted #{x}", :+, :[]=, "\u00e9\n", "#@x #$y #{} #{a; b}"]
  %w[a b] + %i[c d] + %W[a#{b} c] + [%q(x), %Q(y #{z}), %(w)]
  { a: 1, "b" => 2, :c => 3, "d": 4, "e #{f}": 5, **rest, g:, if: 6, [1] => 2 }
  /a#{b}c/i =~ %r{x/y}
  `ls #{dir}`
  %x(ls)
  call(<<~ONE, <<-'TWO', 3)
    first #{deep}
  ONE
    second
  TWO
  <<~SQL.squish
    SELECT 1
  SQL
end

def patterns(config)
  case config
  in { name: String => name, age: 18.. => age, role: "admin" | :root } if age > 1
    name
  in { "quoted": 1, x:, **rest } unless x
    rest
  in { x: nil, **nil } then 1
  in [Integer, *, ->(n) { n > 1 }]
    2
  in [*, 3, *post]
    post
  in Point(x:, y: ^x) | Point[1, 2]
    x
  in Pkg::Point[*, 1, *]
    3
  in first, *others
    first
  in 1,
    1
  in ^(1 + 2) | ^@side
    4
  in (1 | 2)
    4
  in {}
    5
  in []
    6
  in _
    7
  else
    8
  end
  case
  when a then 1
  when b, *c
    2
  end
  config => { db: { user: } }
  config in [a, b]
  puts "yes" if config in { a: 1 }
end
__END__
not ruby at all (
