
target/direct-calls-round2/checked/bin/baseline:     file format elf64-x86-64


Disassembly of section .text:

00000000020e7b10 <<ferroscript::tier0::linked::Data>::plan>:
 20e7b10:	push   %rbp
 20e7b11:	push   %r15
 20e7b13:	push   %r14
 20e7b15:	push   %r13
 20e7b17:	push   %r12
 20e7b19:	push   %rbx
 20e7b1a:	sub    $0x78,%rsp
 20e7b1e:	mov    %r9d,0x24(%rsp)
 20e7b23:	mov    %r8,0x28(%rsp)
 20e7b28:	mov    %rdx,%r15
 20e7b2b:	mov    %rdi,%rbx
 20e7b2e:	movq   $0x0,(%rsp)
 20e7b36:	movq   $0x8,0x8(%rsp)
 20e7b3f:	movq   $0x0,0x10(%rsp)
 20e7b48:	mov    (%rsi),%rax
 20e7b4b:	mov    0x8(%rsi),%rdx
 20e7b4f:	mov    %rdx,%r13
 20e7b52:	sub    %rax,%r13
 20e7b55:	setb   %dil
 20e7b59:	not    %dil
 20e7b5c:	cmp    %rcx,%rdx
 20e7b5f:	setbe  %cl
 20e7b62:	test   %cl,%dil
 20e7b65:	jne    20e7bba <<ferroscript::tier0::linked::Data>::plan+0xaa>
 20e7b67:	lea    0x40(%rsp),%rdi
 20e7b6c:	call   *0x21f6436(%rip)        # 42ddfa8 <_DYNAMIC+0x37e0>
 20e7b72:	lea    -0x208cbd9(%rip),%rdi        # 5afa0 <anon.d1692595b20f130bc68ef6a6afe13f8f.716.llvm.1703320578701525680+0xa0>
 20e7b79:	lea    0x40(%rsp),%rdx
 20e7b7e:	mov    $0x20,%esi
 20e7b83:	call   2213670 <<anyhow::Error>::construct::<anyhow::wrapper::DisplayError<&str>>>
 20e7b88:	mov    %rax,0x8(%rbx)
 20e7b8c:	movq   $0xffffffffffffffff,(%rbx)
 20e7b93:	mov    (%rsp),%rax
 20e7b97:	test   %rax,%rax
 20e7b9a:	je     20e826c <<ferroscript::tier0::linked::Data>::plan+0x75c>
 20e7ba0:	mov    0x8(%rsp),%rdi
 20e7ba5:	shl    $0x3,%rax
 20e7ba9:	lea    (%rax,%rax,2),%rsi
 20e7bad:	xor    %edx,%edx
 20e7baf:	call   *0x21f2eab(%rip)        # 42daa60 <_DYNAMIC+0x298>
 20e7bb5:	jmp    20e826c <<ferroscript::tier0::linked::Data>::plan+0x75c>
 20e7bba:	mov    %rbx,0x18(%rsp)
 20e7bbf:	test   %r13,%r13
 20e7bc2:	je     20e8257 <<ferroscript::tier0::linked::Data>::plan+0x747>
 20e7bc8:	add    %rax,%r15
 20e7bcb:	cmpb   $0x1,0x18(%rsi)
 20e7bcf:	jne    20e802d <<ferroscript::tier0::linked::Data>::plan+0x51d>
 20e7bd5:	xor    %ebp,%ebp
 20e7bd7:	movq   $0x0,0x30(%rsp)
 20e7be0:	jmp    20e7c2a <<ferroscript::tier0::linked::Data>::plan+0x11a>
 20e7be2:	data16 data16 data16 data16 cs nopw 0x0(%rax,%rax,1)
 20e7bf0:	mov    0x8(%rsp),%rax
 20e7bf5:	mov    0x30(%rsp),%rdx
 20e7bfa:	lea    (%rdx,%rdx,2),%rcx
 20e7bfe:	mov    %rbx,(%rax,%rcx,8)
 20e7c02:	mov    %r12d,0x8(%rax,%rcx,8)
 20e7c07:	mov    0x3c(%rsp),%esi
 20e7c0b:	mov    %esi,0xc(%rax,%rcx,8)
 20e7c0f:	mov    %r14d,0x10(%rax,%rcx,8)
 20e7c14:	inc    %rdx
 20e7c17:	mov    %rdx,0x30(%rsp)
 20e7c1c:	mov    %rdx,0x10(%rsp)
 20e7c21:	test   %r13,%r13
 20e7c24:	je     20e8257 <<ferroscript::tier0::linked::Data>::plan+0x747>
 20e7c2a:	cmp    $0x5,%r13
 20e7c2e:	jbe    20e7d80 <<ferroscript::tier0::linked::Data>::plan+0x270>
 20e7c34:	movzbl (%r15),%ebx
 20e7c38:	mov    %ebx,%ecx
 20e7c3a:	and    $0x7f,%ebx
 20e7c3d:	mov    $0x1,%eax
 20e7c42:	test   %cl,%cl
 20e7c44:	jns    20e7cd0 <<ferroscript::tier0::linked::Data>::plan+0x1c0>
 20e7c4a:	movzbl 0x1(%r15),%eax
 20e7c4f:	mov    %eax,%ecx
 20e7c51:	and    $0x7f,%eax
 20e7c54:	shl    $0x7,%eax
 20e7c57:	or     %rax,%rbx
 20e7c5a:	mov    $0x2,%eax
 20e7c5f:	test   %cl,%cl
 20e7c61:	jns    20e7cd0 <<ferroscript::tier0::linked::Data>::plan+0x1c0>
 20e7c63:	movzbl 0x2(%r15),%eax
 20e7c68:	mov    %eax,%ecx
 20e7c6a:	and    $0x7f,%eax
 20e7c6d:	shl    $0xe,%eax
 20e7c70:	or     %rax,%rbx
 20e7c73:	mov    $0x3,%eax
 20e7c78:	test   %cl,%cl
 20e7c7a:	jns    20e7cd0 <<ferroscript::tier0::linked::Data>::plan+0x1c0>
 20e7c7c:	movzbl 0x3(%r15),%eax
 20e7c81:	mov    %eax,%ecx
 20e7c83:	and    $0x7f,%eax
 20e7c86:	shl    $0x15,%eax
 20e7c89:	or     %rax,%rbx
 20e7c8c:	mov    $0x4,%eax
 20e7c91:	test   %cl,%cl
 20e7c93:	jns    20e7cd0 <<ferroscript::tier0::linked::Data>::plan+0x1c0>
 20e7c95:	movzbl 0x4(%r15),%eax
 20e7c9a:	mov    %eax,%ecx
 20e7c9c:	and    $0x7f,%eax
 20e7c9f:	shl    $0x1c,%rax
 20e7ca3:	or     %rax,%rbx
 20e7ca6:	mov    $0x5,%eax
 20e7cab:	test   %cl,%cl
 20e7cad:	jns    20e7cd0 <<ferroscript::tier0::linked::Data>::plan+0x1c0>
 20e7caf:	movzbl 0x5(%r15),%eax
 20e7cb4:	test   %al,%al
 20e7cb6:	js     20e837b <<ferroscript::tier0::linked::Data>::plan+0x86b>
 20e7cbc:	and    $0x7f,%eax
 20e7cbf:	shl    $0x23,%rax
 20e7cc3:	or     %rax,%rbx
 20e7cc6:	mov    $0x6,%eax
 20e7ccb:	nopl   0x0(%rax,%rax,1)
 20e7cd0:	sub    %rax,%r13
 20e7cd3:	add    %rax,%r15
 20e7cd6:	movaps -0x209a02d(%rip),%xmm0        # 4dcb0 <anon.2840fbcff3d118a5932b68ef1bb1a00e.0.llvm.6947190466527267044>
 20e7cdd:	movaps %xmm0,0x40(%rsp)
 20e7ce2:	mov    %ebx,%eax
 20e7ce4:	and    $0x6,%eax
 20e7ce7:	mov    0x40(%rsp,%rax,2),%edx
 20e7ceb:	xor    %r14d,%r14d
 20e7cee:	test   $0x1,%bl
 20e7cf1:	je     20e7ef5 <<ferroscript::tier0::linked::Data>::plan+0x3e5>
 20e7cf7:	cmp    $0x5,%r13
 20e7cfb:	jbe    20e7dd0 <<ferroscript::tier0::linked::Data>::plan+0x2c0>
 20e7d01:	movzbl (%r15),%r14d
 20e7d05:	mov    %r14d,%ecx
 20e7d08:	and    $0x7f,%r14d
 20e7d0c:	mov    $0x1,%eax
 20e7d11:	test   %cl,%cl
 20e7d13:	jns    20e7eeb <<ferroscript::tier0::linked::Data>::plan+0x3db>
 20e7d19:	movzbl 0x1(%r15),%eax
 20e7d1e:	mov    %eax,%ecx
 20e7d20:	and    $0x7f,%eax
 20e7d23:	shl    $0x7,%eax
 20e7d26:	or     %rax,%r14
 20e7d29:	mov    $0x2,%eax
 20e7d2e:	test   %cl,%cl
 20e7d30:	jns    20e7eeb <<ferroscript::tier0::linked::Data>::plan+0x3db>
 20e7d36:	movzbl 0x2(%r15),%eax
 20e7d3b:	mov    %eax,%ecx
 20e7d3d:	and    $0x7f,%eax
 20e7d40:	shl    $0xe,%eax
 20e7d43:	or     %rax,%r14
 20e7d46:	mov    $0x3,%eax
 20e7d4b:	test   %cl,%cl
 20e7d4d:	jns    20e7eeb <<ferroscript::tier0::linked::Data>::plan+0x3db>
 20e7d53:	mov    %edx,%esi
 20e7d55:	movzbl 0x3(%r15),%ecx
 20e7d5a:	mov    %ecx,%edx
 20e7d5c:	and    $0x7f,%ecx
 20e7d5f:	shl    $0x15,%ecx
 20e7d62:	or     %r14,%rcx
 20e7d65:	mov    $0x4,%eax
 20e7d6a:	test   %dl,%dl
 20e7d6c:	js     20e7e8f <<ferroscript::tier0::linked::Data>::plan+0x37f>
 20e7d72:	mov    %rcx,%r14
 20e7d75:	mov    %esi,%edx
 20e7d77:	jmp    20e7eeb <<ferroscript::tier0::linked::Data>::plan+0x3db>
 20e7d7c:	nopl   0x0(%rax)
 20e7d80:	mov    %r13,%rdx
 20e7d83:	neg    %rdx
 20e7d86:	mov    $0x1,%eax
 20e7d8b:	xor    %ecx,%ecx
 20e7d8d:	xor    %ebx,%ebx
 20e7d8f:	nop
 20e7d90:	mov    %rbx,%rsi
 20e7d93:	movzbl -0x1(%r15,%rax,1),%ebx
 20e7d99:	mov    %ebx,%edi
 20e7d9b:	and    $0x7f,%ebx
 20e7d9e:	shl    %cl,%rbx
 20e7da1:	or     %rsi,%rbx
 20e7da4:	test   %dil,%dil
 20e7da7:	jns    20e7cd0 <<ferroscript::tier0::linked::Data>::plan+0x1c0>
 20e7dad:	add    $0x7,%rcx
 20e7db1:	lea    (%rdx,%rax,1),%rsi
 20e7db5:	inc    %rsi
 20e7db8:	inc    %rax
 20e7dbb:	cmp    $0x1,%rsi
 20e7dbf:	jne    20e7d90 <<ferroscript::tier0::linked::Data>::plan+0x280>
 20e7dc1:	jmp    20e8323 <<ferroscript::tier0::linked::Data>::plan+0x813>
 20e7dc6:	cs nopw 0x0(%rax,%rax,1)
 20e7dd0:	mov    $0x21,%esi
 20e7dd5:	test   %r13,%r13
 20e7dd8:	je     20e8328 <<ferroscript::tier0::linked::Data>::plan+0x818>
 20e7dde:	movzbl (%r15),%r14d
 20e7de2:	mov    %r14d,%ecx
 20e7de5:	and    $0x7f,%r14d
 20e7de9:	mov    $0x1,%eax
 20e7dee:	test   %cl,%cl
 20e7df0:	jns    20e7ed0 <<ferroscript::tier0::linked::Data>::plan+0x3c0>
 20e7df6:	cmp    $0x1,%r13
 20e7dfa:	je     20e8328 <<ferroscript::tier0::linked::Data>::plan+0x818>
 20e7e00:	movzbl 0x1(%r15),%eax
 20e7e05:	mov    %eax,%ecx
 20e7e07:	and    $0x7f,%eax
 20e7e0a:	shl    $0x7,%eax
 20e7e0d:	or     %rax,%r14
 20e7e10:	mov    $0x2,%eax
 20e7e15:	test   %cl,%cl
 20e7e17:	jns    20e7ed0 <<ferroscript::tier0::linked::Data>::plan+0x3c0>
 20e7e1d:	cmp    $0x2,%r13
 20e7e21:	je     20e8328 <<ferroscript::tier0::linked::Data>::plan+0x818>
 20e7e27:	movzbl 0x2(%r15),%eax
 20e7e2c:	mov    %eax,%ecx
 20e7e2e:	and    $0x7f,%eax
 20e7e31:	shl    $0xe,%eax
 20e7e34:	or     %rax,%r14
 20e7e37:	mov    $0x3,%eax
 20e7e3c:	test   %cl,%cl
 20e7e3e:	jns    20e7ed0 <<ferroscript::tier0::linked::Data>::plan+0x3c0>
 20e7e44:	cmp    $0x3,%r13
 20e7e48:	je     20e8328 <<ferroscript::tier0::linked::Data>::plan+0x818>
 20e7e4e:	movzbl 0x3(%r15),%eax
 20e7e53:	mov    %eax,%ecx
 20e7e55:	and    $0x7f,%eax
 20e7e58:	shl    $0x15,%eax
 20e7e5b:	or     %rax,%r14
 20e7e5e:	mov    $0x4,%eax
 20e7e63:	test   %cl,%cl
 20e7e65:	jns    20e7ed0 <<ferroscript::tier0::linked::Data>::plan+0x3c0>
 20e7e67:	cmp    $0x4,%r13
 20e7e6b:	je     20e8328 <<ferroscript::tier0::linked::Data>::plan+0x818>
 20e7e71:	movzbl 0x4(%r15),%eax
 20e7e76:	test   %al,%al
 20e7e78:	js     20e8328 <<ferroscript::tier0::linked::Data>::plan+0x818>
 20e7e7e:	and    $0x7f,%eax
 20e7e81:	shl    $0x1c,%rax
 20e7e85:	or     %rax,%r14
 20e7e88:	mov    $0x5,%eax
 20e7e8d:	jmp    20e7ed0 <<ferroscript::tier0::linked::Data>::plan+0x3c0>
 20e7e8f:	movzbl 0x4(%r15),%r14d
 20e7e94:	mov    %r14d,%edx
 20e7e97:	and    $0x7f,%r14d
 20e7e9b:	shl    $0x1c,%r14
 20e7e9f:	or     %rcx,%r14
 20e7ea2:	mov    $0x5,%eax
 20e7ea7:	test   %dl,%dl
 20e7ea9:	jns    20e7ec7 <<ferroscript::tier0::linked::Data>::plan+0x3b7>
 20e7eab:	movzbl 0x5(%r15),%eax
 20e7eb0:	test   %al,%al
 20e7eb2:	js     20e837b <<ferroscript::tier0::linked::Data>::plan+0x86b>
 20e7eb8:	and    $0x7f,%eax
 20e7ebb:	shl    $0x23,%rax
 20e7ebf:	or     %rax,%r14
 20e7ec2:	mov    $0x6,%eax
 20e7ec7:	mov    %esi,%edx
 20e7ec9:	nopl   0x0(%rax)
 20e7ed0:	mov    %r14,%rcx
 20e7ed3:	shr    $0x20,%rcx
 20e7ed7:	jne    20e830f <<ferroscript::tier0::linked::Data>::plan+0x7ff>
 20e7edd:	mov    $0xfffffffc,%ecx
 20e7ee2:	cmp    %rcx,%r14
 20e7ee5:	ja     20e8331 <<ferroscript::tier0::linked::Data>::plan+0x821>
 20e7eeb:	sub    %rax,%r13
 20e7eee:	add    %rax,%r15
 20e7ef1:	add    $0x2,%r14d
 20e7ef5:	mov    %rbx,%rax
 20e7ef8:	shr    $0x4,%rax
 20e7efc:	shl    $0x3c,%rbx
 20e7f00:	sar    $0x3f,%rbx
 20e7f04:	xor    %rax,%rbx
 20e7f07:	add    %rbx,%rbp
 20e7f0a:	mov    %rbp,%r12
 20e7f0d:	shl    $0x20,%r12
 20e7f11:	mov    $0xffffffff,%eax
 20e7f16:	cmp    %rax,%rbp
 20e7f19:	mov    $0x201,%eax
 20e7f1e:	cmovg  %rax,%r12
 20e7f22:	test   %rbp,%rbp
 20e7f25:	mov    $0x301,%eax
 20e7f2a:	cmovs  %rax,%r12
 20e7f2e:	test   %r12b,%r12b
 20e7f31:	jne    20e827e <<ferroscript::tier0::linked::Data>::plan+0x76e>
 20e7f37:	shr    $0x20,%r12
 20e7f3b:	test   %r14d,%r14d
 20e7f3e:	je     20e7fa0 <<ferroscript::tier0::linked::Data>::plan+0x490>
 20e7f40:	mov    %r14d,%eax
 20e7f43:	imul   %rbx,%rax
 20e7f47:	jo     20e82cb <<ferroscript::tier0::linked::Data>::plan+0x7bb>
 20e7f4d:	add    %r12,%rax
 20e7f50:	jo     20e82cb <<ferroscript::tier0::linked::Data>::plan+0x7bb>
 20e7f56:	mov    %rax,%rbp
 20e7f59:	shl    $0x20,%rbp
 20e7f5d:	mov    $0xffffffff,%ecx
 20e7f62:	cmp    %rcx,%rax
 20e7f65:	mov    $0x201,%ecx
 20e7f6a:	cmovg  %rcx,%rbp
 20e7f6e:	test   %rax,%rax
 20e7f71:	mov    $0x301,%eax
 20e7f76:	cmovs  %rax,%rbp
 20e7f7a:	test   %bpl,%bpl
 20e7f7d:	jne    20e82ee <<ferroscript::tier0::linked::Data>::plan+0x7de>
 20e7f83:	inc    %r14d
 20e7f86:	shr    $0x20,%rbp
 20e7f8a:	mov    $0x1d,%esi
 20e7f8f:	cmp    $0x3,%edx
 20e7f92:	jb     20e7fbf <<ferroscript::tier0::linked::Data>::plan+0x4af>
 20e7f94:	jmp    20e7fb5 <<ferroscript::tier0::linked::Data>::plan+0x4a5>
 20e7f96:	cs nopw 0x0(%rax,%rax,1)
 20e7fa0:	mov    $0x1,%r14d
 20e7fa6:	xor    %ebx,%ebx
 20e7fa8:	mov    %r12,%rbp
 20e7fab:	mov    $0x1d,%esi
 20e7fb0:	cmp    $0x3,%edx
 20e7fb3:	jb     20e7fbf <<ferroscript::tier0::linked::Data>::plan+0x4af>
 20e7fb5:	mov    %edx,%eax
 20e7fb7:	neg    %eax
 20e7fb9:	jno    20e8372 <<ferroscript::tier0::linked::Data>::plan+0x862>
 20e7fbf:	lea    -0x1(%r14),%eax
 20e7fc3:	imul   %rbx,%rax
 20e7fc7:	add    %r12,%rax
 20e7fca:	js     20e835c <<ferroscript::tier0::linked::Data>::plan+0x84c>
 20e7fd0:	cmp    %r12,%rax
 20e7fd3:	cmovbe %r12,%rax
 20e7fd7:	add    $0x4,%rax
 20e7fdb:	cmp    0x28(%rsp),%rax
 20e7fe0:	ja     20e835c <<ferroscript::tier0::linked::Data>::plan+0x84c>
 20e7fe6:	cmpb   $0x0,0xb0(%rsp)
 20e7fee:	je     20e7ff9 <<ferroscript::tier0::linked::Data>::plan+0x4e9>
 20e7ff0:	cmp    $0x1,%edx
 20e7ff3:	je     20e7c21 <<ferroscript::tier0::linked::Data>::plan+0x111>
 20e7ff9:	test   $0x7fffffff,%edx
 20e7fff:	jne    20e800c <<ferroscript::tier0::linked::Data>::plan+0x4fc>
 20e8001:	cmpb   $0x0,0x24(%rsp)
 20e8006:	jne    20e7c21 <<ferroscript::tier0::linked::Data>::plan+0x111>
 20e800c:	mov    %edx,0x3c(%rsp)
 20e8010:	mov    0x30(%rsp),%rax
 20e8015:	cmp    (%rsp),%rax
 20e8019:	jne    20e7bf0 <<ferroscript::tier0::linked::Data>::plan+0xe0>
 20e801f:	mov    %rsp,%rdi
 20e8022:	call   *0x21f6e38(%rip)        # 42dee60 <_DYNAMIC+0x4698>
 20e8028:	jmp    20e7bf0 <<ferroscript::tier0::linked::Data>::plan+0xe0>
 20e802d:	cmpb   $0x0,0xb0(%rsp)
 20e8035:	je     20e80ef <<ferroscript::tier0::linked::Data>::plan+0x5df>
 20e803b:	cmpb   $0x0,0x24(%rsp)
 20e8040:	je     20e81a3 <<ferroscript::tier0::linked::Data>::plan+0x693>
 20e8046:	cmp    $0x8,%r13
 20e804a:	jb     20e823c <<ferroscript::tier0::linked::Data>::plan+0x72c>
 20e8050:	xor    %ebx,%ebx
 20e8052:	mov    %rsp,%r12
 20e8055:	data16 cs nopw 0x0(%rax,%rax,1)
 20e8060:	mov    (%r15),%r14d
 20e8063:	mov    0x4(%r15),%ebp
 20e8067:	mov    $0x1d,%esi
 20e806c:	cmp    $0x3,%ebp
 20e806f:	jb     20e807b <<ferroscript::tier0::linked::Data>::plan+0x56b>
 20e8071:	mov    %ebp,%eax
 20e8073:	neg    %eax
 20e8075:	jno    20e8372 <<ferroscript::tier0::linked::Data>::plan+0x862>
 20e807b:	lea    0x4(%r14),%rax
 20e807f:	cmp    0x28(%rsp),%rax
 20e8084:	ja     20e835c <<ferroscript::tier0::linked::Data>::plan+0x84c>
 20e808a:	cmp    $0x2,%ebp
 20e808d:	jb     20e80ce <<ferroscript::tier0::linked::Data>::plan+0x5be>
 20e808f:	mov    %ebp,%eax
 20e8091:	neg    %eax
 20e8093:	jo     20e80ce <<ferroscript::tier0::linked::Data>::plan+0x5be>
 20e8095:	cmp    (%rsp),%rbx
 20e8099:	jne    20e80a4 <<ferroscript::tier0::linked::Data>::plan+0x594>
 20e809b:	mov    %r12,%rdi
 20e809e:	call   *0x21f6dbc(%rip)        # 42dee60 <_DYNAMIC+0x4698>
 20e80a4:	mov    0x8(%rsp),%rax
 20e80a9:	lea    (%rbx,%rbx,2),%rcx
 20e80ad:	movq   $0x0,(%rax,%rcx,8)
 20e80b5:	mov    %r14d,0x8(%rax,%rcx,8)
 20e80ba:	mov    %ebp,0xc(%rax,%rcx,8)
 20e80be:	movl   $0x1,0x10(%rax,%rcx,8)
 20e80c6:	inc    %rbx
 20e80c9:	mov    %rbx,0x10(%rsp)
 20e80ce:	cmp    $0x8,%r13
 20e80d2:	je     20e8257 <<ferroscript::tier0::linked::Data>::plan+0x747>
 20e80d8:	add    $0xfffffffffffffff8,%r13
 20e80dc:	add    $0x8,%r15
 20e80e0:	cmp    $0x8,%r13
 20e80e4:	jae    20e8060 <<ferroscript::tier0::linked::Data>::plan+0x550>
 20e80ea:	jmp    20e823c <<ferroscript::tier0::linked::Data>::plan+0x72c>
 20e80ef:	cmp    $0x8,%r13
 20e80f3:	jb     20e823c <<ferroscript::tier0::linked::Data>::plan+0x72c>
 20e80f9:	xor    %ebx,%ebx
 20e80fb:	mov    0x21f6d5e(%rip),%rbp        # 42dee60 <_DYNAMIC+0x4698>
 20e8102:	data16 data16 data16 data16 cs nopw 0x0(%rax,%rax,1)
 20e8110:	mov    (%r15),%r14d
 20e8113:	mov    0x4(%r15),%r12d
 20e8117:	mov    $0x1d,%esi
 20e811c:	cmp    $0x3,%r12d
 20e8120:	jb     20e812d <<ferroscript::tier0::linked::Data>::plan+0x61d>
 20e8122:	mov    %r12d,%eax
 20e8125:	neg    %eax
 20e8127:	jno    20e8372 <<ferroscript::tier0::linked::Data>::plan+0x862>
 20e812d:	lea    0x4(%r14),%rax
 20e8131:	cmp    0x28(%rsp),%rax
 20e8136:	ja     20e835c <<ferroscript::tier0::linked::Data>::plan+0x84c>
 20e813c:	test   $0x7fffffff,%r12d
 20e8143:	jne    20e814c <<ferroscript::tier0::linked::Data>::plan+0x63c>
 20e8145:	cmpb   $0x0,0x24(%rsp)
 20e814a:	jne    20e8182 <<ferroscript::tier0::linked::Data>::plan+0x672>
 20e814c:	cmp    (%rsp),%rbx
 20e8150:	jne    20e8157 <<ferroscript::tier0::linked::Data>::plan+0x647>
 20e8152:	mov    %rsp,%rdi
 20e8155:	call   *%rbp
 20e8157:	mov    0x8(%rsp),%rax
 20e815c:	lea    (%rbx,%rbx,2),%rcx
 20e8160:	movq   $0x0,(%rax,%rcx,8)
 20e8168:	mov    %r14d,0x8(%rax,%rcx,8)
 20e816d:	mov    %r12d,0xc(%rax,%rcx,8)
 20e8172:	movl   $0x1,0x10(%rax,%rcx,8)
 20e817a:	inc    %rbx
 20e817d:	mov    %rbx,0x10(%rsp)
 20e8182:	cmp    $0x8,%r13
 20e8186:	je     20e8257 <<ferroscript::tier0::linked::Data>::plan+0x747>
 20e818c:	add    $0xfffffffffffffff8,%r13
 20e8190:	add    $0x8,%r15
 20e8194:	cmp    $0x8,%r13
 20e8198:	jae    20e8110 <<ferroscript::tier0::linked::Data>::plan+0x600>
 20e819e:	jmp    20e823c <<ferroscript::tier0::linked::Data>::plan+0x72c>
 20e81a3:	cmp    $0x8,%r13
 20e81a7:	jb     20e823c <<ferroscript::tier0::linked::Data>::plan+0x72c>
 20e81ad:	xor    %ebx,%ebx
 20e81af:	mov    0x21f6caa(%rip),%rbp        # 42dee60 <_DYNAMIC+0x4698>
 20e81b6:	cs nopw 0x0(%rax,%rax,1)
 20e81c0:	mov    (%r15),%r14d
 20e81c3:	mov    0x4(%r15),%r12d
 20e81c7:	mov    $0x1d,%esi
 20e81cc:	cmp    $0x3,%r12d
 20e81d0:	jb     20e81dd <<ferroscript::tier0::linked::Data>::plan+0x6cd>
 20e81d2:	mov    %r12d,%eax
 20e81d5:	neg    %eax
 20e81d7:	jno    20e8372 <<ferroscript::tier0::linked::Data>::plan+0x862>
 20e81dd:	lea    0x4(%r14),%rax
 20e81e1:	cmp    0x28(%rsp),%rax
 20e81e6:	ja     20e835c <<ferroscript::tier0::linked::Data>::plan+0x84c>
 20e81ec:	cmp    $0x1,%r12d
 20e81f0:	je     20e8228 <<ferroscript::tier0::linked::Data>::plan+0x718>
 20e81f2:	cmp    (%rsp),%rbx
 20e81f6:	jne    20e81fd <<ferroscript::tier0::linked::Data>::plan+0x6ed>
 20e81f8:	mov    %rsp,%rdi
 20e81fb:	call   *%rbp
 20e81fd:	mov    0x8(%rsp),%rax
 20e8202:	lea    (%rbx,%rbx,2),%rcx
 20e8206:	movq   $0x0,(%rax,%rcx,8)
 20e820e:	mov    %r14d,0x8(%rax,%rcx,8)
 20e8213:	mov    %r12d,0xc(%rax,%rcx,8)
 20e8218:	movl   $0x1,0x10(%rax,%rcx,8)
 20e8220:	inc    %rbx
 20e8223:	mov    %rbx,0x10(%rsp)
 20e8228:	cmp    $0x8,%r13
 20e822c:	je     20e8257 <<ferroscript::tier0::linked::Data>::plan+0x747>
 20e822e:	add    $0xfffffffffffffff8,%r13
 20e8232:	add    $0x8,%r15
 20e8236:	cmp    $0x7,%r13
 20e823a:	ja     20e81c0 <<ferroscript::tier0::linked::Data>::plan+0x6b0>
 20e823c:	lea    -0x1eb86b1(%rip),%rdi        # 22fb92 <anon.2a34a85f33ed5ca9e86b6d7baf5485be.314.llvm.14203727861541678127+0x633>
 20e8243:	lea    0x210770e(%rip),%rdx        # 41ef958 <anon.2a34a85f33ed5ca9e86b6d7baf5485be.496.llvm.14203727861541678127+0x2a0>
 20e824a:	mov    $0x13,%esi
 20e824f:	call   *0x21f2913(%rip)        # 42dab68 <_DYNAMIC+0x3a0>
 20e8255:	ud2
 20e8257:	mov    0x10(%rsp),%rax
 20e825c:	mov    0x18(%rsp),%rbx
 20e8261:	mov    %rax,0x10(%rbx)
 20e8265:	movups (%rsp),%xmm0
 20e8269:	movups %xmm0,(%rbx)
 20e826c:	mov    %rbx,%rax
 20e826f:	add    $0x78,%rsp
 20e8273:	pop    %rbx
 20e8274:	pop    %r12
 20e8276:	pop    %r13
 20e8278:	pop    %r14
 20e827a:	pop    %r15
 20e827c:	pop    %rbp
 20e827d:	ret
 20e827e:	movabs $0xffffffff00000000,%rax
 20e8288:	add    %rax,%rbx
 20e828b:	movabs $0xfffffffe00000000,%rax
 20e8295:	xor    %ecx,%ecx
 20e8297:	cmp    %rax,%rbx
 20e829a:	seta   %cl
 20e829d:	movabs $0xfffffffe00000001,%rax
 20e82a7:	cmp    %rax,%rbx
 20e82aa:	lea    0x1f(%rcx,%rcx,1),%rdx
 20e82af:	lea    -0x1eb8913(%rip),%rax        # 22f9a3 <anon.2a34a85f33ed5ca9e86b6d7baf5485be.314.llvm.14203727861541678127+0x444>
 20e82b6:	lea    -0x1eb893b(%rip),%rsi        # 22f982 <anon.2a34a85f33ed5ca9e86b6d7baf5485be.314.llvm.14203727861541678127+0x423>
 20e82bd:	cmovb  %rax,%rsi
 20e82c1:	mov    %r12,%rbp
 20e82c4:	mov    0x18(%rsp),%rbx
 20e82c9:	jmp    20e82ff <<ferroscript::tier0::linked::Data>::plan+0x7ef>
 20e82cb:	lea    0x40(%rsp),%rdi
 20e82d0:	call   *0x21f5cd2(%rip)        # 42ddfa8 <_DYNAMIC+0x37e0>
 20e82d6:	lea    -0x1eb895b(%rip),%rdi        # 22f982 <anon.2a34a85f33ed5ca9e86b6d7baf5485be.314.llvm.14203727861541678127+0x423>
 20e82dd:	lea    0x40(%rsp),%rdx
 20e82e2:	mov    $0x21,%esi
 20e82e7:	call   2213670 <<anyhow::Error>::construct::<anyhow::wrapper::DisplayError<&str>>>
 20e82ec:	jmp    20e8352 <<ferroscript::tier0::linked::Data>::plan+0x842>
 20e82ee:	mov    $0x21,%edx
 20e82f3:	mov    0x18(%rsp),%rbx
 20e82f8:	lea    -0x1eb897d(%rip),%rsi        # 22f982 <anon.2a34a85f33ed5ca9e86b6d7baf5485be.314.llvm.14203727861541678127+0x423>
 20e82ff:	shr    $0x8,%rbp
 20e8303:	mov    %ebp,%edi
 20e8305:	call   233c150 <<core::num::error::TryFromIntError as anyhow::context::ext::StdError>::ext_context::<&str>>
 20e830a:	jmp    20e7b88 <<ferroscript::tier0::linked::Data>::plan+0x78>
 20e830f:	mov    $0x2,%edi
 20e8314:	call   22ad590 <<anyhow::Error as core::convert::From<core::num::error::TryFromIntError>>::from>
 20e8319:	mov    0x18(%rsp),%rbx
 20e831e:	jmp    20e7b88 <<ferroscript::tier0::linked::Data>::plan+0x78>
 20e8323:	mov    $0x21,%esi
 20e8328:	lea    -0x1ea719d(%rip),%rdi        # 241192 <anon.2a34a85f33ed5ca9e86b6d7baf5485be.986.llvm.14203727861541678127+0x23fb>
 20e832f:	jmp    20e8363 <<ferroscript::tier0::linked::Data>::plan+0x853>
 20e8331:	lea    0x40(%rsp),%rdi
 20e8336:	call   *0x21f5c6c(%rip)        # 42ddfa8 <_DYNAMIC+0x37e0>
 20e833c:	lea    -0x1eb7733(%rip),%rdi        # 230c10 <anon.2a34a85f33ed5ca9e86b6d7baf5485be.505.llvm.14203727861541678127+0xf36>
 20e8343:	lea    0x40(%rsp),%rdx
 20e8348:	mov    $0x1d,%esi
 20e834d:	call   2213670 <<anyhow::Error>::construct::<anyhow::wrapper::DisplayError<&str>>>
 20e8352:	mov    0x18(%rsp),%rbx
 20e8357:	jmp    20e7b88 <<ferroscript::tier0::linked::Data>::plan+0x78>
 20e835c:	lea    -0x1eb9bda(%rip),%rdi        # 22e789 <anon.0e0d47c90400e0bf66c0c512ade26d1a.536.llvm.13294595005893562063+0x2779>
 20e8363:	call   2212af0 <<anyhow::Error>::msg::<&str>>
 20e8368:	mov    0x18(%rsp),%rbx
 20e836d:	jmp    20e7b88 <<ferroscript::tier0::linked::Data>::plan+0x78>
 20e8372:	lea    -0x1eb8804(%rip),%rdi        # 22fb75 <anon.2a34a85f33ed5ca9e86b6d7baf5485be.314.llvm.14203727861541678127+0x616>
 20e8379:	jmp    20e8363 <<ferroscript::tier0::linked::Data>::plan+0x853>
 20e837b:	mov    $0x21,%esi
 20e8380:	lea    -0x1ea7216(%rip),%rdi        # 241171 <anon.2a34a85f33ed5ca9e86b6d7baf5485be.986.llvm.14203727861541678127+0x23da>
 20e8387:	jmp    20e8363 <<ferroscript::tier0::linked::Data>::plan+0x853>
 20e8389:	jmp    20e8393 <<ferroscript::tier0::linked::Data>::plan+0x883>
 20e838b:	jmp    20e8393 <<ferroscript::tier0::linked::Data>::plan+0x883>
 20e838d:	jmp    20e8393 <<ferroscript::tier0::linked::Data>::plan+0x883>
 20e838f:	jmp    20e8393 <<ferroscript::tier0::linked::Data>::plan+0x883>
 20e8391:	jmp    20e8393 <<ferroscript::tier0::linked::Data>::plan+0x883>
 20e8393:	mov    %rax,%rbx
 20e8396:	mov    (%rsp),%rax
 20e839a:	test   %rax,%rax
 20e839d:	je     20e83b4 <<ferroscript::tier0::linked::Data>::plan+0x8a4>
 20e839f:	mov    0x8(%rsp),%rdi
 20e83a4:	shl    $0x3,%rax
 20e83a8:	lea    (%rax,%rax,2),%rsi
 20e83ac:	xor    %edx,%edx
 20e83ae:	call   *0x21f26ac(%rip)        # 42daa60 <_DYNAMIC+0x298>
 20e83b4:	mov    %rbx,%rdi
 20e83b7:	call   41bf800 <_Unwind_Resume@plt>
