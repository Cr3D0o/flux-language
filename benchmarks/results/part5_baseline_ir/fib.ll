; FLUX compiler native output (LLVM IR backend)
source_filename = "flux"
target triple = "arm64-apple-macosx14.0.0"

declare void @llvm.memcpy.p0.p0.i64(ptr noalias writeonly, ptr noalias readonly, i64, i1 immarg)
declare void @__flux_print_newline() nounwind
declare void @__flux_print_i64(i64) nounwind

define i64 @flux_fib(i64 %v0) {
b0:
  %v3 = icmp slt i64 %v0, 2
  br i1 %v3, label %b1, label %b2
b1:
  ret i64 %v0
b2:
  br label %b3
b3:
  %v6 = sub i64 %v0, 1
  %v7 = call i64 @flux_fib(i64 %v6)
  %v9 = sub i64 %v0, 2
  %v10 = call i64 @flux_fib(i64 %v9)
  %v11 = add i64 %v7, %v10
  ret i64 %v11
}

define i32 @main() {
b0:
  %v0 = call i64 @flux_fib(i64 38)
  call void @__flux_print_i64(i64 %v0)
  call void @__flux_print_newline()
  ret i32 0
}

