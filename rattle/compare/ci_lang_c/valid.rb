# valid.rb ПАПКА: удалить копии, которые сам Ruby не принимает (только разбор, без запуска)
require "prism"
Dir.children(ARGV[0]).each { |f| p = File.join(ARGV[0], f); File.delete(p) unless Prism.parse_success?(File.binread(p)) }
