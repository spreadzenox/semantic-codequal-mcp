require 'set'
def ns(units, times = 5)
  best = 1e18
  times.times { t = Process.clock_gettime(Process::CLOCK_MONOTONIC, :nanosecond); yield; best = [best, Process.clock_gettime(Process::CLOCK_MONOTONIC, :nanosecond) - t].min }
  best / units.to_f
end
N = 20000
xs = (0...N).map { |i| format('k%05d', i) }
puts "step #{ns(N * 7) { s = 0; xs.each { |x| s = s + x.length * 2 } }} scan #{ns(50 * N) { 50.times { xs.include?('absent') } }} find #{ns(50 * N) { 50.times { xs.find { |x| x == 'absent' } } }} " \
     "copy #{ns(2000 * 1000) { a = []; 2000.times { |i| a = a + [i] } }} hash #{ns(5 * N) { 5.times { xs.to_set } }} byte #{ns(2000 * 2000 * 15) { s = ''; 2000.times { s += 'x' * 30 } }}"
