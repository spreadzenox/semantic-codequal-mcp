# Who is really called: every call written in a repository, seen at run time.
#
#   RUBYOPT=-r/oracle/ruby_trace.rb TRACE_ROOT=/repo TRACE_OUT=/out/calls <the test suite>
#
# One line per distinct fact: file, line, name called, name of the method, class
# that defines it (`.` before the name of a class method's class), file and line
# of the definition, ancestors of the receiver's class.
require "set"

module CallOracle
  ROOT = File.realpath(ENV.fetch("TRACE_ROOT")) + "/"
  OUT = "#{ENV.fetch("TRACE_OUT")}.#{$$}"
  SEEN = Set.new
  NAME = Module.instance_method(:name)
  SINGLETON = Module.instance_method(:singleton_class?)
  ANCESTORS = Module.instance_method(:ancestors)
  CLASS = Kernel.instance_method(:class)
  LINES = {}

  def self.label(mod)
    return ".#{label(mod.attached_object)}" if SINGLETON.bind_call(mod) && Module === mod.attached_object
    NAME.bind_call(mod) || "?"
  rescue TypeError, NoMethodError
    "?"
  end

  def self.line_of(receiver)
    if Module === receiver
      [".", receiver]
    else
      ["", CLASS.bind_call(receiver)]
    end => [mark, mod]
    LINES[[mark, mod]] ||= begin
      names = ANCESTORS.bind_call(mod).first(80).map { |m| mark + label(m) }
      names += ANCESTORS.bind_call(mod.singleton_class).first(80).map { |m| label(m) } if mark == "."
      names.uniq.join(" ")
    end
  end

  TRACE = TracePoint.new(:call, :c_call) do |tp|
    if tp.event == :call
      at = caller_locations(2, 1)&.first or next
      path, line = at.absolute_path || at.path, at.lineno
      defined = "#{tp.path}:#{tp.lineno}"
    else
      path, line, defined = tp.path, tp.lineno, "c"
    end
    next unless path&.start_with?(ROOT)
    key = [path, line, tp.callee_id, tp.defined_class, defined, CLASS.bind_call(tp.self)]
    next unless SEEN.add?(key)
    fact = [path.delete_prefix(ROOT), line, tp.callee_id, tp.method_id, label(tp.defined_class),
            defined.delete_prefix(ROOT), line_of(tp.self)]
    (@facts ||= []) << fact.join("\t")
  rescue StandardError
    nil
  end

  def self.finish
    TRACE.disable
    File.write(OUT, @facts.join("\n") + "\n") if @facts
  end
end

at_exit { CallOracle.finish }
CallOracle::TRACE.enable
