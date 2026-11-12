
target/direct-calls-round2/checked/bin/previous:     file format elf64-x86-64


Disassembly of section .text:

0000000001dedcb0 <<ferroscript::tier0::linked::Data>::plan>:
 1dedcb0:	push   %rbp
 1dedcb1:	push   %r15
 1dedcb3:	push   %r14
 1dedcb5:	push   %r13
 1dedcb7:	push   %r12
 1dedcb9:	push   %rbx
 1dedcba:	sub    $0x98,%rsp
 1dedcc1:	mov    %r9d,0x44(%rsp)
 1dedcc6:	mov    %r8,0x50(%rsp)
 1dedccb:	mov    %rdx,%r8
 1dedcce:	mov    %rdi,0x8(%rsp)
 1dedcd3:	movq   $0x0,0x20(%rsp)
 1dedcdc:	movq   $0x8,0x28(%rsp)
 1dedce5:	movq   $0x0,0x30(%rsp)
 1dedcee:	mov    (%rsi),%rax
 1dedcf1:	mov    0x8(%rsi),%rdx
 1dedcf5:	mov    %rdx,%rbx
 1dedcf8:	sub    %rax,%rbx
 1dedcfb:	setb   %dil
 1dedcff:	not    %dil
 1dedd02:	cmp    %rcx,%rdx
 1dedd05:	setbe  %cl
 1dedd08:	test   %cl,%dil
 1dedd0b:	jne    1dedd66 <<ferroscript::tier0::linked::Data>::plan+0xb6>
 1dedd0d:	lea    0x60(%rsp),%rdi
 1dedd12:	call   *0x24ffec8(%rip)        # 42edbe0 <_DYNAMIC+0x3818>
 1dedd18:	mov    0x8(%rsp),%rbx
 1dedd1d:	lea    -0x1d928e4(%rip),%rdi        # 5b440 <anon.d1692595b20f130bc68ef6a6afe13f8f.716.llvm.1703320578701525680+0x80>
 1dedd24:	lea    0x60(%rsp),%rdx
 1dedd29:	mov    $0x20,%esi
 1dedd2e:	call   211f3e0 <<anyhow::Error>::construct::<anyhow::wrapper::DisplayError<&str>>>
 1dedd33:	mov    %rax,0x8(%rbx)
 1dedd37:	movq   $0xffffffffffffffff,(%rbx)
 1dedd3e:	mov    0x20(%rsp),%rax
 1dedd43:	test   %rax,%rax
 1dedd46:	je     1dee328 <<ferroscript::tier0::linked::Data>::plan+0x678>
 1dedd4c:	mov    0x28(%rsp),%rdi
 1dedd51:	shl    $0x3,%rax
 1dedd55:	lea    (%rax,%rax,2),%rsi
 1dedd59:	xor    %edx,%edx
 1dedd5b:	call   *0x24fc8ff(%rip)        # 42ea660 <_DYNAMIC+0x298>
 1dedd61:	jmp    1dee328 <<ferroscript::tier0::linked::Data>::plan+0x678>
 1dedd66:	test   %rbx,%rbx
 1dedd69:	je     1dee312 <<ferroscript::tier0::linked::Data>::plan+0x662>
 1dedd6f:	add    %rax,%r8
 1dedd72:	movzbl 0x18(%rsi),%eax
 1dedd76:	mov    %al,0x17(%rsp)
 1dedd7a:	mov    $0x1,%cl
 1dedd7c:	movq   $0x0,0x38(%rsp)
 1dedd85:	movq   $0x0,0x48(%rsp)
 1dedd8e:	xor    %r15d,%r15d
 1dedd91:	movl   $0x0,0x1c(%rsp)
 1dedd99:	movl   $0x0,0x18(%rsp)
 1dedda1:	xor    %eax,%eax
 1dedda3:	data16 data16 data16 cs nopw 0x0(%rax,%rax,1)
 1deddb0:	cmpb   $0x0,0x17(%rsp)
 1deddb5:	je     1dede80 <<ferroscript::tier0::linked::Data>::plan+0x1d0>
 1deddbb:	test   $0x1,%cl
 1deddbe:	je     1dedf30 <<ferroscript::tier0::linked::Data>::plan+0x280>
 1deddc4:	cmp    $0x5,%rbx
 1deddc8:	jbe    1dedf3a <<ferroscript::tier0::linked::Data>::plan+0x28a>
 1deddce:	movzbl (%r8),%ecx
 1deddd2:	mov    %ecx,%edx
 1deddd4:	and    $0x7f,%ecx
 1deddd7:	mov    $0x1,%eax
 1dedddc:	test   %dl,%dl
 1deddde:	jns    1dedff0 <<ferroscript::tier0::linked::Data>::plan+0x340>
 1dedde4:	movzbl 0x1(%r8),%eax
 1dedde9:	mov    %eax,%edx
 1deddeb:	and    $0x7f,%eax
 1deddee:	shl    $0x7,%eax
 1deddf1:	or     %rax,%rcx
 1deddf4:	mov    $0x2,%eax
 1deddf9:	test   %dl,%dl
 1deddfb:	jns    1dedff0 <<ferroscript::tier0::linked::Data>::plan+0x340>
 1dede01:	movzbl 0x2(%r8),%eax
 1dede06:	mov    %eax,%edx
 1dede08:	and    $0x7f,%eax
 1dede0b:	shl    $0xe,%eax
 1dede0e:	or     %rax,%rcx
 1dede11:	mov    $0x3,%eax
 1dede16:	test   %dl,%dl
 1dede18:	jns    1dedff0 <<ferroscript::tier0::linked::Data>::plan+0x340>
 1dede1e:	movzbl 0x3(%r8),%eax
 1dede23:	mov    %eax,%edx
 1dede25:	and    $0x7f,%eax
 1dede28:	shl    $0x15,%eax
 1dede2b:	or     %rax,%rcx
 1dede2e:	mov    $0x4,%eax
 1dede33:	test   %dl,%dl
 1dede35:	jns    1dedff0 <<ferroscript::tier0::linked::Data>::plan+0x340>
 1dede3b:	movzbl 0x4(%r8),%eax
 1dede40:	mov    %eax,%edx
 1dede42:	and    $0x7f,%eax
 1dede45:	shl    $0x1c,%rax
 1dede49:	or     %rax,%rcx
 1dede4c:	mov    $0x5,%eax
 1dede51:	test   %dl,%dl
 1dede53:	jns    1dedff0 <<ferroscript::tier0::linked::Data>::plan+0x340>
 1dede59:	movzbl 0x5(%r8),%eax
 1dede5e:	test   %al,%al
 1dede60:	js     1dee454 <<ferroscript::tier0::linked::Data>::plan+0x7a4>
 1dede66:	and    $0x7f,%eax
 1dede69:	shl    $0x23,%rax
 1dede6d:	or     %rax,%rcx
 1dede70:	mov    $0x6,%eax
 1dede75:	jmp    1dedff0 <<ferroscript::tier0::linked::Data>::plan+0x340>
 1dede7a:	nopw   0x0(%rax,%rax,1)
 1dede80:	cmp    $0x7,%rbx
 1dede84:	jbe    1dee430 <<ferroscript::tier0::linked::Data>::plan+0x780>
 1dede8a:	mov    (%r8),%r14d
 1dede8d:	mov    0x4(%r8),%r12d
 1dede91:	add    $0x8,%r8
 1dede95:	add    $0xfffffffffffffff8,%rbx
 1dede99:	xor    %r13d,%r13d
 1dede9c:	mov    %r14d,%ecx
 1dede9f:	test   %eax,%eax
 1dedea1:	mov    %r8,0x58(%rsp)
 1dedea6:	je     1dee23c <<ferroscript::tier0::linked::Data>::plan+0x58c>
 1dedeac:	mov    %eax,%edx
 1dedeae:	imul   %r13,%rdx
 1dedeb2:	jo     1dee33d <<ferroscript::tier0::linked::Data>::plan+0x68d>
 1dedeb8:	add    %rcx,%rdx
 1dedebb:	jo     1dee33d <<ferroscript::tier0::linked::Data>::plan+0x68d>
 1dedec1:	mov    $0x201,%esi
 1dedec6:	mov    $0xffffffff,%edi
 1dedecb:	cmp    %rdi,%rdx
 1dedece:	jg     1dedef0 <<ferroscript::tier0::linked::Data>::plan+0x240>
 1deded0:	mov    %rdx,%rsi
 1deded3:	shl    $0x20,%rsi
 1deded7:	mov    $0x301,%r15d
 1dededd:	test   %rdx,%rdx
 1dedee0:	jns    1dedefb <<ferroscript::tier0::linked::Data>::plan+0x24b>
 1dedee2:	test   %r15b,%r15b
 1dedee5:	je     1dedf07 <<ferroscript::tier0::linked::Data>::plan+0x257>
 1dedee7:	jmp    1dee368 <<ferroscript::tier0::linked::Data>::plan+0x6b8>
 1dedeec:	nopl   0x0(%rax)
 1dedef0:	mov    $0x301,%r15d
 1dedef6:	test   %rdx,%rdx
 1dedef9:	js     1dedee2 <<ferroscript::tier0::linked::Data>::plan+0x232>
 1dedefb:	mov    %rsi,%r15
 1dedefe:	test   %r15b,%r15b
 1dedf01:	jne    1dee368 <<ferroscript::tier0::linked::Data>::plan+0x6b8>
 1dedf07:	inc    %eax
 1dedf09:	shr    $0x20,%r15
 1dedf0d:	movl   $0x0,0x18(%rsp)
 1dedf15:	mov    %eax,%ebp
 1dedf17:	mov    $0x1d,%esi
 1dedf1c:	cmp    $0x3,%r12d
 1dedf20:	jb     1dee25d <<ferroscript::tier0::linked::Data>::plan+0x5ad>
 1dedf26:	jmp    1dee252 <<ferroscript::tier0::linked::Data>::plan+0x5a2>
 1dedf2b:	nopl   0x0(%rax,%rax,1)
 1dedf30:	mov    0x48(%rsp),%r13
 1dedf35:	jmp    1dee1c0 <<ferroscript::tier0::linked::Data>::plan+0x510>
 1dedf3a:	mov    $0x21,%esi
 1dedf3f:	test   %rbx,%rbx
 1dedf42:	je     1dee411 <<ferroscript::tier0::linked::Data>::plan+0x761>
 1dedf48:	movzbl (%r8),%ecx
 1dedf4c:	mov    %ecx,%edx
 1dedf4e:	and    $0x7f,%ecx
 1dedf51:	mov    $0x1,%eax
 1dedf56:	test   %dl,%dl
 1dedf58:	jns    1dedff0 <<ferroscript::tier0::linked::Data>::plan+0x340>
 1dedf5e:	cmp    $0x1,%rbx
 1dedf62:	je     1dee411 <<ferroscript::tier0::linked::Data>::plan+0x761>
 1dedf68:	movzbl 0x1(%r8),%eax
 1dedf6d:	mov    %eax,%edx
 1dedf6f:	and    $0x7f,%eax
 1dedf72:	shl    $0x7,%eax
 1dedf75:	or     %rax,%rcx
 1dedf78:	mov    $0x2,%eax
 1dedf7d:	test   %dl,%dl
 1dedf7f:	jns    1dedff0 <<ferroscript::tier0::linked::Data>::plan+0x340>
 1dedf81:	cmp    $0x2,%rbx
 1dedf85:	je     1dee411 <<ferroscript::tier0::linked::Data>::plan+0x761>
 1dedf8b:	movzbl 0x2(%r8),%eax
 1dedf90:	mov    %eax,%edx
 1dedf92:	and    $0x7f,%eax
 1dedf95:	shl    $0xe,%eax
 1dedf98:	or     %rax,%rcx
 1dedf9b:	mov    $0x3,%eax
 1dedfa0:	test   %dl,%dl
 1dedfa2:	jns    1dedff0 <<ferroscript::tier0::linked::Data>::plan+0x340>
 1dedfa4:	cmp    $0x3,%rbx
 1dedfa8:	je     1dee411 <<ferroscript::tier0::linked::Data>::plan+0x761>
 1dedfae:	movzbl 0x3(%r8),%eax
 1dedfb3:	mov    %eax,%edx
 1dedfb5:	and    $0x7f,%eax
 1dedfb8:	shl    $0x15,%eax
 1dedfbb:	or     %rax,%rcx
 1dedfbe:	mov    $0x4,%eax
 1dedfc3:	test   %dl,%dl
 1dedfc5:	jns    1dedff0 <<ferroscript::tier0::linked::Data>::plan+0x340>
 1dedfc7:	cmp    $0x4,%rbx
 1dedfcb:	je     1dee411 <<ferroscript::tier0::linked::Data>::plan+0x761>
 1dedfd1:	movzbl 0x4(%r8),%eax
 1dedfd6:	test   %al,%al
 1dedfd8:	js     1dee411 <<ferroscript::tier0::linked::Data>::plan+0x761>
 1dedfde:	and    $0x7f,%eax
 1dedfe1:	shl    $0x1c,%rax
 1dedfe5:	or     %rax,%rcx
 1dedfe8:	mov    $0x5,%eax
 1dedfed:	nopl   (%rax)
 1dedff0:	sub    %rax,%rbx
 1dedff3:	add    %rax,%r8
 1dedff6:	mov    %rcx,%rax
 1dedff9:	shr    $0x4,%rax
 1dedffd:	mov    %rcx,%r13
 1dee000:	shl    $0x3c,%r13
 1dee004:	sar    $0x3f,%r13
 1dee008:	xor    %rax,%r13
 1dee00b:	movaps -0x1d9ffe2(%rip),%xmm0        # 4e030 <anon.2840fbcff3d118a5932b68ef1bb1a00e.0.llvm.6947190466527267044>
 1dee012:	movaps %xmm0,0x60(%rsp)
 1dee017:	mov    %ecx,%eax
 1dee019:	and    $0x6,%eax
 1dee01c:	mov    0x60(%rsp,%rax,2),%eax
 1dee020:	mov    %eax,0x1c(%rsp)
 1dee024:	mov    $0x1,%eax
 1dee029:	test   $0x1,%cl
 1dee02c:	je     1dee1c0 <<ferroscript::tier0::linked::Data>::plan+0x510>
 1dee032:	cmp    $0x5,%rbx
 1dee036:	jbe    1dee0a7 <<ferroscript::tier0::linked::Data>::plan+0x3f7>
 1dee038:	movzbl (%r8),%eax
 1dee03c:	mov    %eax,%edx
 1dee03e:	and    $0x7f,%eax
 1dee041:	mov    $0x1,%ecx
 1dee046:	test   %dl,%dl
 1dee048:	jns    1dee099 <<ferroscript::tier0::linked::Data>::plan+0x3e9>
 1dee04a:	movzbl 0x1(%r8),%ecx
 1dee04f:	mov    %ecx,%edx
 1dee051:	and    $0x7f,%ecx
 1dee054:	shl    $0x7,%ecx
 1dee057:	or     %rcx,%rax
 1dee05a:	mov    $0x2,%ecx
 1dee05f:	test   %dl,%dl
 1dee061:	jns    1dee099 <<ferroscript::tier0::linked::Data>::plan+0x3e9>
 1dee063:	movzbl 0x2(%r8),%ecx
 1dee068:	mov    %ecx,%edx
 1dee06a:	and    $0x7f,%ecx
 1dee06d:	shl    $0xe,%ecx
 1dee070:	or     %rcx,%rax
 1dee073:	mov    $0x3,%ecx
 1dee078:	test   %dl,%dl
 1dee07a:	jns    1dee099 <<ferroscript::tier0::linked::Data>::plan+0x3e9>
 1dee07c:	movzbl 0x3(%r8),%ecx
 1dee081:	mov    %ecx,%edx
 1dee083:	and    $0x7f,%ecx
 1dee086:	shl    $0x15,%ecx
 1dee089:	or     %rcx,%rax
 1dee08c:	mov    $0x4,%ecx
 1dee091:	test   %dl,%dl
 1dee093:	js     1dee164 <<ferroscript::tier0::linked::Data>::plan+0x4b4>
 1dee099:	sub    %rcx,%rbx
 1dee09c:	add    %rcx,%r8
 1dee09f:	add    $0x3,%eax
 1dee0a2:	jmp    1dee1c0 <<ferroscript::tier0::linked::Data>::plan+0x510>
 1dee0a7:	mov    $0x21,%esi
 1dee0ac:	test   %rbx,%rbx
 1dee0af:	je     1dee411 <<ferroscript::tier0::linked::Data>::plan+0x761>
 1dee0b5:	movzbl (%r8),%ecx
 1dee0b9:	mov    %ecx,%edx
 1dee0bb:	and    $0x7f,%ecx
 1dee0be:	mov    $0x1,%eax
 1dee0c3:	test   %dl,%dl
 1dee0c5:	jns    1dee19a <<ferroscript::tier0::linked::Data>::plan+0x4ea>
 1dee0cb:	cmp    $0x1,%rbx
 1dee0cf:	je     1dee411 <<ferroscript::tier0::linked::Data>::plan+0x761>
 1dee0d5:	movzbl 0x1(%r8),%eax
 1dee0da:	mov    %eax,%edx
 1dee0dc:	and    $0x7f,%eax
 1dee0df:	shl    $0x7,%eax
 1dee0e2:	or     %rax,%rcx
 1dee0e5:	mov    $0x2,%eax
 1dee0ea:	test   %dl,%dl
 1dee0ec:	jns    1dee19a <<ferroscript::tier0::linked::Data>::plan+0x4ea>
 1dee0f2:	cmp    $0x2,%rbx
 1dee0f6:	je     1dee411 <<ferroscript::tier0::linked::Data>::plan+0x761>
 1dee0fc:	movzbl 0x2(%r8),%eax
 1dee101:	mov    %eax,%edx
 1dee103:	and    $0x7f,%eax
 1dee106:	shl    $0xe,%eax
 1dee109:	or     %rax,%rcx
 1dee10c:	mov    $0x3,%eax
 1dee111:	test   %dl,%dl
 1dee113:	jns    1dee19a <<ferroscript::tier0::linked::Data>::plan+0x4ea>
 1dee119:	cmp    $0x3,%rbx
 1dee11d:	je     1dee411 <<ferroscript::tier0::linked::Data>::plan+0x761>
 1dee123:	movzbl 0x3(%r8),%eax
 1dee128:	mov    %eax,%edx
 1dee12a:	and    $0x7f,%eax
 1dee12d:	shl    $0x15,%eax
 1dee130:	or     %rax,%rcx
 1dee133:	mov    $0x4,%eax
 1dee138:	test   %dl,%dl
 1dee13a:	jns    1dee19a <<ferroscript::tier0::linked::Data>::plan+0x4ea>
 1dee13c:	cmp    $0x4,%rbx
 1dee140:	je     1dee411 <<ferroscript::tier0::linked::Data>::plan+0x761>
 1dee146:	movzbl 0x4(%r8),%eax
 1dee14b:	test   %al,%al
 1dee14d:	js     1dee411 <<ferroscript::tier0::linked::Data>::plan+0x761>
 1dee153:	and    $0x7f,%eax
 1dee156:	shl    $0x1c,%rax
 1dee15a:	or     %rax,%rcx
 1dee15d:	mov    $0x5,%eax
 1dee162:	jmp    1dee19a <<ferroscript::tier0::linked::Data>::plan+0x4ea>
 1dee164:	movzbl 0x4(%r8),%ecx
 1dee169:	mov    %ecx,%edx
 1dee16b:	and    $0x7f,%ecx
 1dee16e:	shl    $0x1c,%rcx
 1dee172:	or     %rax,%rcx
 1dee175:	mov    $0x5,%eax
 1dee17a:	test   %dl,%dl
 1dee17c:	jns    1dee19a <<ferroscript::tier0::linked::Data>::plan+0x4ea>
 1dee17e:	movzbl 0x5(%r8),%eax
 1dee183:	test   %al,%al
 1dee185:	js     1dee454 <<ferroscript::tier0::linked::Data>::plan+0x7a4>
 1dee18b:	and    $0x7f,%eax
 1dee18e:	shl    $0x23,%rax
 1dee192:	or     %rax,%rcx
 1dee195:	mov    $0x6,%eax
 1dee19a:	mov    %rcx,%rdx
 1dee19d:	shr    $0x20,%rdx
 1dee1a1:	jne    1dee3d2 <<ferroscript::tier0::linked::Data>::plan+0x722>
 1dee1a7:	mov    $0xfffffffd,%edx
 1dee1ac:	cmp    %rdx,%rcx
 1dee1af:	jae    1dee3e6 <<ferroscript::tier0::linked::Data>::plan+0x736>
 1dee1b5:	add    %rax,%r8
 1dee1b8:	sub    %rax,%rbx
 1dee1bb:	add    $0x3,%ecx
 1dee1be:	mov    %ecx,%eax
 1dee1c0:	mov    %r15d,%ecx
 1dee1c3:	add    %r13,%rcx
 1dee1c6:	mov    %rcx,%rdx
 1dee1c9:	shr    $0x20,%rdx
 1dee1cd:	mov    $0x201,%edx
 1dee1d2:	jne    1dee200 <<ferroscript::tier0::linked::Data>::plan+0x550>
 1dee1d4:	mov    %rcx,%rdx
 1dee1d7:	shl    $0x20,%rdx
 1dee1db:	mov    $0x301,%r14d
 1dee1e1:	test   %rcx,%rcx
 1dee1e4:	jns    1dee20b <<ferroscript::tier0::linked::Data>::plan+0x55b>
 1dee1e6:	cmp    $0x1,%r14b
 1dee1ea:	jne    1dee218 <<ferroscript::tier0::linked::Data>::plan+0x568>
 1dee1ec:	jmp    1dee379 <<ferroscript::tier0::linked::Data>::plan+0x6c9>
 1dee1f1:	data16 data16 data16 data16 data16 cs nopw 0x0(%rax,%rax,1)
 1dee200:	mov    $0x301,%r14d
 1dee206:	test   %rcx,%rcx
 1dee209:	js     1dee1e6 <<ferroscript::tier0::linked::Data>::plan+0x536>
 1dee20b:	mov    %rdx,%r14
 1dee20e:	cmp    $0x1,%r14b
 1dee212:	je     1dee379 <<ferroscript::tier0::linked::Data>::plan+0x6c9>
 1dee218:	shr    $0x20,%r14
 1dee21c:	dec    %eax
 1dee21e:	mov    %r13,0x48(%rsp)
 1dee223:	mov    %eax,0x18(%rsp)
 1dee227:	mov    0x1c(%rsp),%r12d
 1dee22c:	mov    %r14d,%ecx
 1dee22f:	test   %eax,%eax
 1dee231:	mov    %r8,0x58(%rsp)
 1dee236:	jne    1dedeac <<ferroscript::tier0::linked::Data>::plan+0x1fc>
 1dee23c:	mov    $0x1,%ebp
 1dee241:	mov    %r14d,%r15d
 1dee244:	xor    %r13d,%r13d
 1dee247:	mov    $0x1d,%esi
 1dee24c:	cmp    $0x3,%r12d
 1dee250:	jb     1dee25d <<ferroscript::tier0::linked::Data>::plan+0x5ad>
 1dee252:	mov    %r12d,%eax
 1dee255:	neg    %eax
 1dee257:	jno    1dee44b <<ferroscript::tier0::linked::Data>::plan+0x79b>
 1dee25d:	mov    %ebp,%eax
 1dee25f:	sub    $0x1,%eax
 1dee262:	mov    $0x0,%edx
 1dee267:	cmovb  %edx,%eax
 1dee26a:	imul   %r13,%rax
 1dee26e:	add    %rcx,%rax
 1dee271:	js     1dee41a <<ferroscript::tier0::linked::Data>::plan+0x76a>
 1dee277:	cmp    %rcx,%rax
 1dee27a:	cmova  %rax,%rcx
 1dee27e:	add    $0x4,%rcx
 1dee282:	cmp    0x50(%rsp),%rcx
 1dee287:	ja     1dee41a <<ferroscript::tier0::linked::Data>::plan+0x76a>
 1dee28d:	xor    %eax,%eax
 1dee28f:	cmpb   $0x0,0xd0(%rsp)
 1dee297:	je     1dee29f <<ferroscript::tier0::linked::Data>::plan+0x5ef>
 1dee299:	cmp    $0x1,%r12d
 1dee29d:	je     1dee2f7 <<ferroscript::tier0::linked::Data>::plan+0x647>
 1dee29f:	test   $0x7fffffff,%r12d
 1dee2a6:	jne    1dee2af <<ferroscript::tier0::linked::Data>::plan+0x5ff>
 1dee2a8:	cmpb   $0x0,0x44(%rsp)
 1dee2ad:	jne    1dee2f7 <<ferroscript::tier0::linked::Data>::plan+0x647>
 1dee2af:	mov    0x38(%rsp),%rax
 1dee2b4:	cmp    0x20(%rsp),%rax
 1dee2b9:	jne    1dee2c6 <<ferroscript::tier0::linked::Data>::plan+0x616>
 1dee2bb:	lea    0x20(%rsp),%rdi
 1dee2c0:	call   *0x25002da(%rip)        # 42ee5a0 <_DYNAMIC+0x41d8>
 1dee2c6:	mov    0x28(%rsp),%rax
 1dee2cb:	mov    0x38(%rsp),%rdx
 1dee2d0:	lea    (%rdx,%rdx,2),%rcx
 1dee2d4:	mov    %r13,(%rax,%rcx,8)
 1dee2d8:	mov    %r14d,0x8(%rax,%rcx,8)
 1dee2dd:	mov    %r12d,0xc(%rax,%rcx,8)
 1dee2e2:	mov    %ebp,0x10(%rax,%rcx,8)
 1dee2e6:	inc    %rdx
 1dee2e9:	mov    %rdx,0x38(%rsp)
 1dee2ee:	mov    %rdx,0x30(%rsp)
 1dee2f3:	mov    0x18(%rsp),%eax
 1dee2f7:	test   %eax,%eax
 1dee2f9:	sete   %cl
 1dee2fc:	test   %rbx,%rbx
 1dee2ff:	mov    0x58(%rsp),%r8
 1dee304:	jne    1deddb0 <<ferroscript::tier0::linked::Data>::plan+0x100>
 1dee30a:	test   %eax,%eax
 1dee30c:	jne    1deddb0 <<ferroscript::tier0::linked::Data>::plan+0x100>
 1dee312:	mov    0x30(%rsp),%rax
 1dee317:	mov    0x8(%rsp),%rbx
 1dee31c:	mov    %rax,0x10(%rbx)
 1dee320:	movups 0x20(%rsp),%xmm0
 1dee325:	movups %xmm0,(%rbx)
 1dee328:	mov    %rbx,%rax
 1dee32b:	add    $0x98,%rsp
 1dee332:	pop    %rbx
 1dee333:	pop    %r12
 1dee335:	pop    %r13
 1dee337:	pop    %r14
 1dee339:	pop    %r15
 1dee33b:	pop    %rbp
 1dee33c:	ret
 1dee33d:	lea    0x60(%rsp),%rdi
 1dee342:	call   *0x24ff898(%rip)        # 42edbe0 <_DYNAMIC+0x3818>
 1dee348:	mov    0x8(%rsp),%rbx
 1dee34d:	lea    -0x1d376d7(%rip),%rdi        # b6c7d <anon.60f285b95b0ceddb5b007df3213b68ac.620.llvm.18021785401984108529+0xf89>
 1dee354:	lea    0x60(%rsp),%rdx
 1dee359:	mov    $0x21,%esi
 1dee35e:	call   211f3e0 <<anyhow::Error>::construct::<anyhow::wrapper::DisplayError<&str>>>
 1dee363:	jmp    1dedd33 <<ferroscript::tier0::linked::Data>::plan+0x83>
 1dee368:	mov    $0x21,%edx
 1dee36d:	mov    %r15,%r14
 1dee370:	lea    -0x1d376fa(%rip),%rsi        # b6c7d <anon.60f285b95b0ceddb5b007df3213b68ac.620.llvm.18021785401984108529+0xf89>
 1dee377:	jmp    1dee3bc <<ferroscript::tier0::linked::Data>::plan+0x70c>
 1dee379:	movabs $0xffffffff00000000,%rax
 1dee383:	add    %rax,%r13
 1dee386:	movabs $0xfffffffe00000000,%rax
 1dee390:	xor    %ecx,%ecx
 1dee392:	cmp    %rax,%r13
 1dee395:	seta   %cl
 1dee398:	movabs $0xfffffffe00000001,%rax
 1dee3a2:	cmp    %rax,%r13
 1dee3a5:	lea    0x1f(%rcx,%rcx,1),%rdx
 1dee3aa:	lea    -0x1cc31f6(%rip),%rax        # 12b1bb <anon.fce6a742b3d54b504caeda717e6a3ea3.338.llvm.18368398709025343007>
 1dee3b1:	lea    -0x1cc321e(%rip),%rsi        # 12b19a <anon.fce6a742b3d54b504caeda717e6a3ea3.337.llvm.18368398709025343007>
 1dee3b8:	cmovb  %rax,%rsi
 1dee3bc:	shr    $0x8,%r14
 1dee3c0:	mov    %r14d,%edi
 1dee3c3:	call   228a000 <<core::num::error::TryFromIntError as anyhow::context::ext::StdError>::ext_context::<&str>>
 1dee3c8:	mov    0x8(%rsp),%rbx
 1dee3cd:	jmp    1dedd33 <<ferroscript::tier0::linked::Data>::plan+0x83>
 1dee3d2:	mov    $0x2,%edi
 1dee3d7:	call   21c1d00 <<anyhow::Error as core::convert::From<core::num::error::TryFromIntError>>::from>
 1dee3dc:	mov    0x8(%rsp),%rbx
 1dee3e1:	jmp    1dedd33 <<ferroscript::tier0::linked::Data>::plan+0x83>
 1dee3e6:	lea    0x60(%rsp),%rdi
 1dee3eb:	call   *0x24ff7ef(%rip)        # 42edbe0 <_DYNAMIC+0x3818>
 1dee3f1:	mov    0x8(%rsp),%rbx
 1dee3f6:	lea    -0x1d3779d(%rip),%rdi        # b6c60 <anon.60f285b95b0ceddb5b007df3213b68ac.620.llvm.18021785401984108529+0xf6c>
 1dee3fd:	lea    0x60(%rsp),%rdx
 1dee402:	mov    $0x1d,%esi
 1dee407:	call   211f3e0 <<anyhow::Error>::construct::<anyhow::wrapper::DisplayError<&str>>>
 1dee40c:	jmp    1dedd33 <<ferroscript::tier0::linked::Data>::plan+0x83>
 1dee411:	lea    -0x1d27216(%rip),%rdi        # c7202 <anon.60f285b95b0ceddb5b007df3213b68ac.1138.llvm.18021785401984108529+0x23fb>
 1dee418:	jmp    1dee421 <<ferroscript::tier0::linked::Data>::plan+0x771>
 1dee41a:	lea    -0x1d3a01c(%rip),%rdi        # b4405 <anon.c296551c55b748af44fc478c0b9a5e14.810.llvm.7326192228249446352+0x20c7>
 1dee421:	mov    0x8(%rsp),%rbx
 1dee426:	call   211e860 <<anyhow::Error>::msg::<&str>>
 1dee42b:	jmp    1dedd33 <<ferroscript::tier0::linked::Data>::plan+0x83>
 1dee430:	lea    -0x1d38bd3(%rip),%rdi        # b5864 <anon.60f285b95b0ceddb5b007df3213b68ac.378.llvm.18021785401984108529+0x5f3>
 1dee437:	lea    0x2401062(%rip),%rdx        # 41ef4a0 <anon.60f285b95b0ceddb5b007df3213b68ac.576.llvm.18021785401984108529+0x588>
 1dee43e:	mov    $0x13,%esi
 1dee443:	call   *0x24fc31f(%rip)        # 42ea768 <_DYNAMIC+0x3a0>
 1dee449:	ud2
 1dee44b:	lea    -0x1d38c0b(%rip),%rdi        # b5847 <anon.60f285b95b0ceddb5b007df3213b68ac.378.llvm.18021785401984108529+0x5d6>
 1dee452:	jmp    1dee421 <<ferroscript::tier0::linked::Data>::plan+0x771>
 1dee454:	mov    $0x21,%esi
 1dee459:	mov    0x8(%rsp),%rbx
 1dee45e:	lea    -0x1d27284(%rip),%rdi        # c71e1 <anon.60f285b95b0ceddb5b007df3213b68ac.1138.llvm.18021785401984108529+0x23da>
 1dee465:	jmp    1dee426 <<ferroscript::tier0::linked::Data>::plan+0x776>
 1dee467:	jmp    1dee46b <<ferroscript::tier0::linked::Data>::plan+0x7bb>
 1dee469:	jmp    1dee46b <<ferroscript::tier0::linked::Data>::plan+0x7bb>
 1dee46b:	mov    %rax,%rbx
 1dee46e:	mov    0x20(%rsp),%rax
 1dee473:	test   %rax,%rax
 1dee476:	je     1dee48d <<ferroscript::tier0::linked::Data>::plan+0x7dd>
 1dee478:	mov    0x28(%rsp),%rdi
 1dee47d:	shl    $0x3,%rax
 1dee481:	lea    (%rax,%rax,2),%rsi
 1dee485:	xor    %edx,%edx
 1dee487:	call   *0x24fc1d3(%rip)        # 42ea660 <_DYNAMIC+0x298>
 1dee48d:	mov    %rbx,%rdi
 1dee490:	call   41cf600 <_Unwind_Resume@plt>
