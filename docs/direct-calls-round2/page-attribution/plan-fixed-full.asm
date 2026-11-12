
target/page-attribution/final/bin/after:     file format elf64-x86-64


Disassembly of section .text:

000000000227ea20 <<ferroscript::tier0::linked::Data>::plan>:
 227ea20:	push   %rbp
 227ea21:	push   %r15
 227ea23:	push   %r14
 227ea25:	push   %r13
 227ea27:	push   %r12
 227ea29:	push   %rbx
 227ea2a:	sub    $0x78,%rsp
 227ea2e:	mov    %r9d,0x1c(%rsp)
 227ea33:	mov    %rdx,%r15
 227ea36:	mov    %rdi,%r14
 227ea39:	cmpb   $0x0,0x18(%rsi)
 227ea3d:	je     227eab5 <<ferroscript::tier0::linked::Data>::plan+0x95>
 227ea3f:	mov    (%rsi),%rax
 227ea42:	mov    0x8(%rsi),%rdx
 227ea46:	mov    %rdx,%rbp
 227ea49:	sub    %rax,%rbp
 227ea4c:	jb     227f163 <<ferroscript::tier0::linked::Data>::plan+0x743>
 227ea52:	cmp    %rcx,%rdx
 227ea55:	ja     227f163 <<ferroscript::tier0::linked::Data>::plan+0x743>
 227ea5b:	movq   $0x0,(%rsp)
 227ea63:	movq   $0x8,0x8(%rsp)
 227ea6c:	movq   $0x0,0x10(%rsp)
 227ea75:	test   %rbp,%rbp
 227ea78:	je     227ef9e <<ferroscript::tier0::linked::Data>::plan+0x57e>
 227ea7e:	cmp    $0x3,%r8
 227ea82:	jbe    227efbc <<ferroscript::tier0::linked::Data>::plan+0x59c>
 227ea88:	mov    %r14,0x20(%rsp)
 227ea8d:	add    %rax,%r15
 227ea90:	add    $0xfffffffffffffffc,%r8
 227ea94:	mov    $0xffffffff,%eax
 227ea99:	cmp    %rax,%r8
 227ea9c:	cmovae %rax,%r8
 227eaa0:	xor    %ebx,%ebx
 227eaa2:	movq   $0x0,0x28(%rsp)
 227eaab:	mov    %r8,0x38(%rsp)
 227eab0:	jmp    227eb50 <<ferroscript::tier0::linked::Data>::plan+0x130>
 227eab5:	movq   $0x0,(%rsp)
 227eabd:	movq   $0x8,0x8(%rsp)
 227eac6:	movq   $0x0,0x10(%rsp)
 227eacf:	mov    (%rsi),%rax
 227ead2:	mov    0x8(%rsi),%rbx
 227ead6:	cmp    %rax,%rbx
 227ead9:	setae  %dl
 227eadc:	cmp    %rcx,%rbx
 227eadf:	setbe  %cl
 227eae2:	test   %cl,%dl
 227eae4:	jne    227eed5 <<ferroscript::tier0::linked::Data>::plan+0x4b5>
 227eaea:	lea    0x40(%rsp),%rdi
 227eaef:	call   *0x2089413(%rip)        # 4307f08 <_DYNAMIC+0x36a0>
 227eaf5:	lea    -0x222325c(%rip),%rdi        # 5b8a0 <anon.d1692595b20f130bc68ef6a6afe13f8f.716.llvm.1703320578701525680+0x60>
 227eafc:	lea    0x40(%rsp),%rdx
 227eb01:	mov    $0x20,%esi
 227eb06:	call   207d140 <<anyhow::Error>::construct::<anyhow::wrapper::DisplayError<&str>>>
 227eb0b:	jmp    227f219 <<ferroscript::tier0::linked::Data>::plan+0x7f9>
 227eb10:	mov    0x8(%rsp),%rax
 227eb15:	mov    0x28(%rsp),%rdx
 227eb1a:	lea    (%rdx,%rdx,2),%rcx
 227eb1e:	mov    %r12,(%rax,%rcx,8)
 227eb22:	mov    %r14d,0x8(%rax,%rcx,8)
 227eb27:	mov    %r13d,0xc(%rax,%rcx,8)
 227eb2c:	mov    0x30(%rsp),%rsi
 227eb31:	mov    %esi,0x10(%rax,%rcx,8)
 227eb35:	inc    %rdx
 227eb38:	mov    %rdx,0x28(%rsp)
 227eb3d:	mov    %rdx,0x10(%rsp)
 227eb42:	test   %rbp,%rbp
 227eb45:	mov    0x38(%rsp),%r8
 227eb4a:	je     227f125 <<ferroscript::tier0::linked::Data>::plan+0x705>
 227eb50:	mov    %rbx,%r14
 227eb53:	cmp    $0x5,%rbp
 227eb57:	jbe    227ec50 <<ferroscript::tier0::linked::Data>::plan+0x230>
 227eb5d:	movzbl (%r15),%eax
 227eb61:	mov    %eax,%ecx
 227eb63:	and    $0x7f,%eax
 227eb66:	mov    $0x1,%edx
 227eb6b:	test   %cl,%cl
 227eb6d:	jns    227ec00 <<ferroscript::tier0::linked::Data>::plan+0x1e0>
 227eb73:	movzbl 0x1(%r15),%ecx
 227eb78:	mov    %ecx,%esi
 227eb7a:	and    $0x7f,%ecx
 227eb7d:	shl    $0x7,%ecx
 227eb80:	or     %rcx,%rax
 227eb83:	mov    $0x2,%edx
 227eb88:	test   %sil,%sil
 227eb8b:	jns    227ec00 <<ferroscript::tier0::linked::Data>::plan+0x1e0>
 227eb8d:	movzbl 0x2(%r15),%ecx
 227eb92:	mov    %ecx,%esi
 227eb94:	and    $0x7f,%ecx
 227eb97:	shl    $0xe,%ecx
 227eb9a:	or     %rcx,%rax
 227eb9d:	mov    $0x3,%edx
 227eba2:	test   %sil,%sil
 227eba5:	jns    227ec00 <<ferroscript::tier0::linked::Data>::plan+0x1e0>
 227eba7:	movzbl 0x3(%r15),%ecx
 227ebac:	mov    %ecx,%esi
 227ebae:	and    $0x7f,%ecx
 227ebb1:	shl    $0x15,%ecx
 227ebb4:	or     %rcx,%rax
 227ebb7:	mov    $0x4,%edx
 227ebbc:	test   %sil,%sil
 227ebbf:	jns    227ec00 <<ferroscript::tier0::linked::Data>::plan+0x1e0>
 227ebc1:	movzbl 0x4(%r15),%ecx
 227ebc6:	mov    %ecx,%esi
 227ebc8:	and    $0x7f,%ecx
 227ebcb:	shl    $0x1c,%rcx
 227ebcf:	or     %rcx,%rax
 227ebd2:	mov    $0x5,%edx
 227ebd7:	test   %sil,%sil
 227ebda:	jns    227ec00 <<ferroscript::tier0::linked::Data>::plan+0x1e0>
 227ebdc:	movzbl 0x5(%r15),%ecx
 227ebe1:	test   %cl,%cl
 227ebe3:	js     227f25d <<ferroscript::tier0::linked::Data>::plan+0x83d>
 227ebe9:	and    $0x7f,%ecx
 227ebec:	shl    $0x23,%rcx
 227ebf0:	or     %rcx,%rax
 227ebf3:	mov    $0x6,%edx
 227ebf8:	nopl   0x0(%rax,%rax,1)
 227ec00:	mov    %rax,%rcx
 227ec03:	shr    $0x4,%rcx
 227ec07:	mov    %rax,%r12
 227ec0a:	shl    $0x3c,%r12
 227ec0e:	sar    $0x3f,%r12
 227ec12:	xor    %rcx,%r12
 227ec15:	add    %r12,%r14
 227ec18:	mov    $0x1d,%esi
 227ec1d:	cmp    %r8,%r14
 227ec20:	ja     227f208 <<ferroscript::tier0::linked::Data>::plan+0x7e8>
 227ec26:	sub    %rdx,%rbp
 227ec29:	add    %rdx,%r15
 227ec2c:	test   $0x1,%al
 227ec2e:	jne    227eca0 <<ferroscript::tier0::linked::Data>::plan+0x280>
 227ec30:	mov    $0x1,%ecx
 227ec35:	mov    %rcx,0x30(%rsp)
 227ec3a:	xor    %r12d,%r12d
 227ec3d:	mov    %r14,%rbx
 227ec40:	jmp    227ee6c <<ferroscript::tier0::linked::Data>::plan+0x44c>
 227ec45:	data16 cs nopw 0x0(%rax,%rax,1)
 227ec50:	mov    %rbp,%rsi
 227ec53:	neg    %rsi
 227ec56:	mov    $0x1,%edx
 227ec5b:	xor    %ecx,%ecx
 227ec5d:	xor    %eax,%eax
 227ec5f:	nop
 227ec60:	mov    %rax,%rdi
 227ec63:	movzbl -0x1(%r15,%rdx,1),%eax
 227ec69:	mov    %eax,%r9d
 227ec6c:	and    $0x7f,%eax
 227ec6f:	shl    %cl,%rax
 227ec72:	or     %rdi,%rax
 227ec75:	test   %r9b,%r9b
 227ec78:	jns    227ec00 <<ferroscript::tier0::linked::Data>::plan+0x1e0>
 227ec7a:	add    $0x7,%rcx
 227ec7e:	lea    (%rsi,%rdx,1),%rdi
 227ec82:	inc    %rdi
 227ec85:	inc    %rdx
 227ec88:	cmp    $0x1,%rdi
 227ec8c:	jne    227ec60 <<ferroscript::tier0::linked::Data>::plan+0x240>
 227ec8e:	jmp    227f1ac <<ferroscript::tier0::linked::Data>::plan+0x78c>
 227ec93:	data16 data16 data16 cs nopw 0x0(%rax,%rax,1)
 227eca0:	cmp    $0x5,%rbp
 227eca4:	jbe    227ed20 <<ferroscript::tier0::linked::Data>::plan+0x300>
 227eca6:	movzbl (%r15),%r8d
 227ecaa:	mov    %r8d,%edx
 227ecad:	and    $0x7f,%r8d
 227ecb1:	mov    $0x1,%ecx
 227ecb6:	test   %dl,%dl
 227ecb8:	jns    227ee3b <<ferroscript::tier0::linked::Data>::plan+0x41b>
 227ecbe:	movzbl 0x1(%r15),%ecx
 227ecc3:	mov    %ecx,%edx
 227ecc5:	and    $0x7f,%ecx
 227ecc8:	shl    $0x7,%ecx
 227eccb:	or     %rcx,%r8
 227ecce:	mov    $0x2,%ecx
 227ecd3:	test   %dl,%dl
 227ecd5:	jns    227ee3b <<ferroscript::tier0::linked::Data>::plan+0x41b>
 227ecdb:	movzbl 0x2(%r15),%ecx
 227ece0:	mov    %ecx,%edx
 227ece2:	and    $0x7f,%ecx
 227ece5:	shl    $0xe,%ecx
 227ece8:	or     %rcx,%r8
 227eceb:	mov    $0x3,%ecx
 227ecf0:	test   %dl,%dl
 227ecf2:	jns    227ee3b <<ferroscript::tier0::linked::Data>::plan+0x41b>
 227ecf8:	movzbl 0x3(%r15),%edx
 227ecfd:	mov    %edx,%edi
 227ecff:	and    $0x7f,%edx
 227ed02:	shl    $0x15,%edx
 227ed05:	or     %r8,%rdx
 227ed08:	mov    $0x4,%ecx
 227ed0d:	test   %dil,%dil
 227ed10:	js     227edda <<ferroscript::tier0::linked::Data>::plan+0x3ba>
 227ed16:	mov    %rdx,%r8
 227ed19:	jmp    227ee3b <<ferroscript::tier0::linked::Data>::plan+0x41b>
 227ed1e:	xchg   %ax,%ax
 227ed20:	test   %rbp,%rbp
 227ed23:	je     227f1fa <<ferroscript::tier0::linked::Data>::plan+0x7da>
 227ed29:	movzbl (%r15),%r8d
 227ed2d:	mov    %r8d,%edx
 227ed30:	and    $0x7f,%r8d
 227ed34:	mov    $0x1,%ecx
 227ed39:	test   %dl,%dl
 227ed3b:	jns    227ee20 <<ferroscript::tier0::linked::Data>::plan+0x400>
 227ed41:	cmp    $0x1,%rbp
 227ed45:	je     227f1fa <<ferroscript::tier0::linked::Data>::plan+0x7da>
 227ed4b:	movzbl 0x1(%r15),%ecx
 227ed50:	mov    %ecx,%edx
 227ed52:	and    $0x7f,%ecx
 227ed55:	shl    $0x7,%ecx
 227ed58:	or     %rcx,%r8
 227ed5b:	mov    $0x2,%ecx
 227ed60:	test   %dl,%dl
 227ed62:	jns    227ee20 <<ferroscript::tier0::linked::Data>::plan+0x400>
 227ed68:	cmp    $0x2,%rbp
 227ed6c:	je     227f1fa <<ferroscript::tier0::linked::Data>::plan+0x7da>
 227ed72:	movzbl 0x2(%r15),%ecx
 227ed77:	mov    %ecx,%edx
 227ed79:	and    $0x7f,%ecx
 227ed7c:	shl    $0xe,%ecx
 227ed7f:	or     %rcx,%r8
 227ed82:	mov    $0x3,%ecx
 227ed87:	test   %dl,%dl
 227ed89:	jns    227ee20 <<ferroscript::tier0::linked::Data>::plan+0x400>
 227ed8f:	cmp    $0x3,%rbp
 227ed93:	je     227f1fa <<ferroscript::tier0::linked::Data>::plan+0x7da>
 227ed99:	movzbl 0x3(%r15),%ecx
 227ed9e:	mov    %ecx,%edx
 227eda0:	and    $0x7f,%ecx
 227eda3:	shl    $0x15,%ecx
 227eda6:	or     %rcx,%r8
 227eda9:	mov    $0x4,%ecx
 227edae:	test   %dl,%dl
 227edb0:	jns    227ee20 <<ferroscript::tier0::linked::Data>::plan+0x400>
 227edb2:	cmp    $0x4,%rbp
 227edb6:	je     227f1fa <<ferroscript::tier0::linked::Data>::plan+0x7da>
 227edbc:	movzbl 0x4(%r15),%ecx
 227edc1:	test   %cl,%cl
 227edc3:	js     227f1fa <<ferroscript::tier0::linked::Data>::plan+0x7da>
 227edc9:	and    $0x7f,%ecx
 227edcc:	shl    $0x1c,%rcx
 227edd0:	or     %rcx,%r8
 227edd3:	mov    $0x5,%ecx
 227edd8:	jmp    227ee20 <<ferroscript::tier0::linked::Data>::plan+0x400>
 227edda:	movzbl 0x4(%r15),%r8d
 227eddf:	mov    %r8d,%edi
 227ede2:	and    $0x7f,%r8d
 227ede6:	shl    $0x1c,%r8
 227edea:	or     %rdx,%r8
 227eded:	mov    $0x5,%ecx
 227edf2:	test   %dil,%dil
 227edf5:	jns    227ee20 <<ferroscript::tier0::linked::Data>::plan+0x400>
 227edf7:	movzbl 0x5(%r15),%ecx
 227edfc:	test   %cl,%cl
 227edfe:	js     227f25d <<ferroscript::tier0::linked::Data>::plan+0x83d>
 227ee04:	and    $0x7f,%ecx
 227ee07:	shl    $0x23,%rcx
 227ee0b:	or     %rcx,%r8
 227ee0e:	mov    $0x6,%ecx
 227ee13:	data16 data16 data16 cs nopw 0x0(%rax,%rax,1)
 227ee20:	mov    %r8,%rdx
 227ee23:	shr    $0x20,%rdx
 227ee27:	jne    227f19b <<ferroscript::tier0::linked::Data>::plan+0x77b>
 227ee2d:	mov    $0xfffffffd,%edx
 227ee32:	cmp    %rdx,%r8
 227ee35:	jae    227f1ba <<ferroscript::tier0::linked::Data>::plan+0x79a>
 227ee3b:	lea    0x2(%r8),%rbx
 227ee3f:	imul   %r12,%rbx
 227ee43:	jo     227f140 <<ferroscript::tier0::linked::Data>::plan+0x720>
 227ee49:	add    %r14,%rbx
 227ee4c:	jo     227f140 <<ferroscript::tier0::linked::Data>::plan+0x720>
 227ee52:	cmp    0x38(%rsp),%rbx
 227ee57:	ja     227f208 <<ferroscript::tier0::linked::Data>::plan+0x7e8>
 227ee5d:	add    %rcx,%r15
 227ee60:	sub    %rcx,%rbp
 227ee63:	add    $0x3,%r8d
 227ee67:	mov    %r8,0x30(%rsp)
 227ee6c:	movaps -0x2230853(%rip),%xmm0        # 4e620 <anon.2840fbcff3d118a5932b68ef1bb1a00e.0.llvm.6947190466527267044>
 227ee73:	movaps %xmm0,0x40(%rsp)
 227ee78:	and    $0x6,%eax
 227ee7b:	mov    0x40(%rsp,%rax,2),%r13d
 227ee80:	cmpb   $0x0,0xb0(%rsp)
 227ee88:	je     227ee94 <<ferroscript::tier0::linked::Data>::plan+0x474>
 227ee8a:	cmp    $0x1,%r13d
 227ee8e:	je     227eb42 <<ferroscript::tier0::linked::Data>::plan+0x122>
 227ee94:	test   %r13d,%r13d
 227ee97:	je     227eead <<ferroscript::tier0::linked::Data>::plan+0x48d>
 227ee99:	cmpb   $0x0,0x1c(%rsp)
 227ee9e:	je     227eeb8 <<ferroscript::tier0::linked::Data>::plan+0x498>
 227eea0:	mov    %r13d,%eax
 227eea3:	neg    %eax
 227eea5:	jo     227eb42 <<ferroscript::tier0::linked::Data>::plan+0x122>
 227eeab:	jmp    227eeb8 <<ferroscript::tier0::linked::Data>::plan+0x498>
 227eead:	cmpb   $0x0,0x1c(%rsp)
 227eeb2:	jne    227eb42 <<ferroscript::tier0::linked::Data>::plan+0x122>
 227eeb8:	mov    0x28(%rsp),%rax
 227eebd:	cmp    (%rsp),%rax
 227eec1:	jne    227eb10 <<ferroscript::tier0::linked::Data>::plan+0xf0>
 227eec7:	mov    %rsp,%rdi
 227eeca:	call   *0x208b708(%rip)        # 430a5d8 <_DYNAMIC+0x5d70>
 227eed0:	jmp    227eb10 <<ferroscript::tier0::linked::Data>::plan+0xf0>
 227eed5:	mov    %r14,0x20(%rsp)
 227eeda:	sub    %rax,%rbx
 227eedd:	je     227f125 <<ferroscript::tier0::linked::Data>::plan+0x705>
 227eee3:	mov    %r8,%rbp
 227eee6:	add    %rax,%r15
 227eee9:	cmpb   $0x0,0xb0(%rsp)
 227eef1:	je     227efe2 <<ferroscript::tier0::linked::Data>::plan+0x5c2>
 227eef7:	cmpb   $0x0,0x1c(%rsp)
 227eefc:	je     227f081 <<ferroscript::tier0::linked::Data>::plan+0x661>
 227ef02:	cmp    $0x8,%rbx
 227ef06:	jb     227f10a <<ferroscript::tier0::linked::Data>::plan+0x6ea>
 227ef0c:	xor    %r14d,%r14d
 227ef0f:	nop
 227ef10:	mov    (%r15),%r12d
 227ef13:	mov    0x4(%r15),%r13d
 227ef17:	cmp    $0x3,%r13d
 227ef1b:	jb     227ef28 <<ferroscript::tier0::linked::Data>::plan+0x508>
 227ef1d:	mov    %r13d,%eax
 227ef20:	neg    %eax
 227ef22:	jno    227f254 <<ferroscript::tier0::linked::Data>::plan+0x834>
 227ef28:	lea    0x4(%r12),%rax
 227ef2d:	cmp    %rbp,%rax
 227ef30:	ja     227f1e2 <<ferroscript::tier0::linked::Data>::plan+0x7c2>
 227ef36:	cmp    $0x2,%r13d
 227ef3a:	jb     227ef7d <<ferroscript::tier0::linked::Data>::plan+0x55d>
 227ef3c:	mov    %r13d,%eax
 227ef3f:	neg    %eax
 227ef41:	jo     227ef7d <<ferroscript::tier0::linked::Data>::plan+0x55d>
 227ef43:	cmp    (%rsp),%r14
 227ef47:	jne    227ef52 <<ferroscript::tier0::linked::Data>::plan+0x532>
 227ef49:	mov    %rsp,%rdi
 227ef4c:	call   *0x208b686(%rip)        # 430a5d8 <_DYNAMIC+0x5d70>
 227ef52:	mov    0x8(%rsp),%rax
 227ef57:	lea    (%r14,%r14,2),%rcx
 227ef5b:	movq   $0x0,(%rax,%rcx,8)
 227ef63:	mov    %r12d,0x8(%rax,%rcx,8)
 227ef68:	mov    %r13d,0xc(%rax,%rcx,8)
 227ef6d:	movl   $0x1,0x10(%rax,%rcx,8)
 227ef75:	inc    %r14
 227ef78:	mov    %r14,0x10(%rsp)
 227ef7d:	cmp    $0x8,%rbx
 227ef81:	je     227f125 <<ferroscript::tier0::linked::Data>::plan+0x705>
 227ef87:	add    $0xfffffffffffffff8,%rbx
 227ef8b:	add    $0x8,%r15
 227ef8f:	cmp    $0x8,%rbx
 227ef93:	jae    227ef10 <<ferroscript::tier0::linked::Data>::plan+0x4f0>
 227ef99:	jmp    227f10a <<ferroscript::tier0::linked::Data>::plan+0x6ea>
 227ef9e:	mov    0x10(%rsp),%rax
 227efa3:	mov    %rax,0x10(%r14)
 227efa7:	mov    (%rsp),%rax
 227efab:	mov    %rax,(%r14)
 227efae:	mov    0x8(%rsp),%rax
 227efb3:	mov    %rax,0x8(%r14)
 227efb7:	jmp    227f242 <<ferroscript::tier0::linked::Data>::plan+0x822>
 227efbc:	lea    0x40(%rsp),%rdi
 227efc1:	call   *0x2088f41(%rip)        # 4307f08 <_DYNAMIC+0x36a0>
 227efc7:	lea    -0x20cd5d5(%rip),%rdi        # 1b19f9 <anon.b89062b327114c9217e9595637e8874a.1.llvm.2133475339045316601+0x98>
 227efce:	lea    0x40(%rsp),%rdx
 227efd3:	mov    $0x1d,%esi
 227efd8:	call   207d140 <<anyhow::Error>::construct::<anyhow::wrapper::DisplayError<&str>>>
 227efdd:	jmp    227f219 <<ferroscript::tier0::linked::Data>::plan+0x7f9>
 227efe2:	cmp    $0x8,%rbx
 227efe6:	jb     227f10a <<ferroscript::tier0::linked::Data>::plan+0x6ea>
 227efec:	xor    %r14d,%r14d
 227efef:	nop
 227eff0:	mov    (%r15),%r12d
 227eff3:	mov    0x4(%r15),%r13d
 227eff7:	cmp    $0x3,%r13d
 227effb:	jb     227f008 <<ferroscript::tier0::linked::Data>::plan+0x5e8>
 227effd:	mov    %r13d,%eax
 227f000:	neg    %eax
 227f002:	jno    227f254 <<ferroscript::tier0::linked::Data>::plan+0x834>
 227f008:	lea    0x4(%r12),%rax
 227f00d:	cmp    %rbp,%rax
 227f010:	ja     227f1e2 <<ferroscript::tier0::linked::Data>::plan+0x7c2>
 227f016:	test   $0x7fffffff,%r13d
 227f01d:	jne    227f026 <<ferroscript::tier0::linked::Data>::plan+0x606>
 227f01f:	cmpb   $0x0,0x1c(%rsp)
 227f024:	jne    227f060 <<ferroscript::tier0::linked::Data>::plan+0x640>
 227f026:	cmp    (%rsp),%r14
 227f02a:	jne    227f035 <<ferroscript::tier0::linked::Data>::plan+0x615>
 227f02c:	mov    %rsp,%rdi
 227f02f:	call   *0x208b5a3(%rip)        # 430a5d8 <_DYNAMIC+0x5d70>
 227f035:	mov    0x8(%rsp),%rax
 227f03a:	lea    (%r14,%r14,2),%rcx
 227f03e:	movq   $0x0,(%rax,%rcx,8)
 227f046:	mov    %r12d,0x8(%rax,%rcx,8)
 227f04b:	mov    %r13d,0xc(%rax,%rcx,8)
 227f050:	movl   $0x1,0x10(%rax,%rcx,8)
 227f058:	inc    %r14
 227f05b:	mov    %r14,0x10(%rsp)
 227f060:	cmp    $0x8,%rbx
 227f064:	je     227f125 <<ferroscript::tier0::linked::Data>::plan+0x705>
 227f06a:	add    $0xfffffffffffffff8,%rbx
 227f06e:	add    $0x8,%r15
 227f072:	cmp    $0x8,%rbx
 227f076:	jae    227eff0 <<ferroscript::tier0::linked::Data>::plan+0x5d0>
 227f07c:	jmp    227f10a <<ferroscript::tier0::linked::Data>::plan+0x6ea>
 227f081:	cmp    $0x8,%rbx
 227f085:	jb     227f10a <<ferroscript::tier0::linked::Data>::plan+0x6ea>
 227f08b:	xor    %r14d,%r14d
 227f08e:	xchg   %ax,%ax
 227f090:	mov    (%r15),%r12d
 227f093:	mov    0x4(%r15),%r13d
 227f097:	cmp    $0x3,%r13d
 227f09b:	jb     227f0a8 <<ferroscript::tier0::linked::Data>::plan+0x688>
 227f09d:	mov    %r13d,%eax
 227f0a0:	neg    %eax
 227f0a2:	jno    227f254 <<ferroscript::tier0::linked::Data>::plan+0x834>
 227f0a8:	lea    0x4(%r12),%rax
 227f0ad:	cmp    %rbp,%rax
 227f0b0:	ja     227f1e2 <<ferroscript::tier0::linked::Data>::plan+0x7c2>
 227f0b6:	cmp    $0x1,%r13d
 227f0ba:	je     227f0f6 <<ferroscript::tier0::linked::Data>::plan+0x6d6>
 227f0bc:	cmp    (%rsp),%r14
 227f0c0:	jne    227f0cb <<ferroscript::tier0::linked::Data>::plan+0x6ab>
 227f0c2:	mov    %rsp,%rdi
 227f0c5:	call   *0x208b50d(%rip)        # 430a5d8 <_DYNAMIC+0x5d70>
 227f0cb:	mov    0x8(%rsp),%rax
 227f0d0:	lea    (%r14,%r14,2),%rcx
 227f0d4:	movq   $0x0,(%rax,%rcx,8)
 227f0dc:	mov    %r12d,0x8(%rax,%rcx,8)
 227f0e1:	mov    %r13d,0xc(%rax,%rcx,8)
 227f0e6:	movl   $0x1,0x10(%rax,%rcx,8)
 227f0ee:	inc    %r14
 227f0f1:	mov    %r14,0x10(%rsp)
 227f0f6:	cmp    $0x8,%rbx
 227f0fa:	je     227f125 <<ferroscript::tier0::linked::Data>::plan+0x705>
 227f0fc:	add    $0xfffffffffffffff8,%rbx
 227f100:	add    $0x8,%r15
 227f104:	cmp    $0x7,%rbx
 227f108:	ja     227f090 <<ferroscript::tier0::linked::Data>::plan+0x670>
 227f10a:	lea    -0x20cbe89(%rip),%rdi        # 1b3288 <anon.b89062b327114c9217e9595637e8874a.443.llvm.2133475339045316601+0x110>
 227f111:	lea    0x1fa5fc8(%rip),%rdx        # 42250e0 <anon.b89062b327114c9217e9595637e8874a.521.llvm.2133475339045316601+0x60>
 227f118:	mov    $0x13,%esi
 227f11d:	call   *0x2085ae5(%rip)        # 4304c08 <_DYNAMIC+0x3a0>
 227f123:	ud2
 227f125:	mov    0x10(%rsp),%rax
 227f12a:	mov    0x20(%rsp),%r14
 227f12f:	mov    %rax,0x10(%r14)
 227f133:	movups (%rsp),%xmm0
 227f137:	movups %xmm0,(%r14)
 227f13b:	jmp    227f242 <<ferroscript::tier0::linked::Data>::plan+0x822>
 227f140:	lea    0x40(%rsp),%rdi
 227f145:	call   *0x2088dbd(%rip)        # 4307f08 <_DYNAMIC+0x36a0>
 227f14b:	lea    -0x20cbd6f(%rip),%rdi        # 1b33e3 <anon.b89062b327114c9217e9595637e8874a.528.llvm.2133475339045316601+0x97>
 227f152:	lea    0x40(%rsp),%rdx
 227f157:	mov    $0x21,%esi
 227f15c:	call   207d140 <<anyhow::Error>::construct::<anyhow::wrapper::DisplayError<&str>>>
 227f161:	jmp    227f1db <<ferroscript::tier0::linked::Data>::plan+0x7bb>
 227f163:	mov    %r14,%rbx
 227f166:	lea    0x40(%rsp),%r14
 227f16b:	mov    %r14,%rdi
 227f16e:	call   *0x2088d94(%rip)        # 4307f08 <_DYNAMIC+0x36a0>
 227f174:	lea    -0x22238db(%rip),%rdi        # 5b8a0 <anon.d1692595b20f130bc68ef6a6afe13f8f.716.llvm.1703320578701525680+0x60>
 227f17b:	mov    $0x20,%esi
 227f180:	mov    %r14,%rdx
 227f183:	mov    %rbx,%r14
 227f186:	call   207d140 <<anyhow::Error>::construct::<anyhow::wrapper::DisplayError<&str>>>
 227f18b:	mov    %rax,0x8(%rbx)
 227f18f:	movq   $0xffffffffffffffff,(%rbx)
 227f196:	jmp    227f242 <<ferroscript::tier0::linked::Data>::plan+0x822>
 227f19b:	mov    $0x2,%edi
 227f1a0:	call   20e8550 <<anyhow::Error as core::convert::From<core::num::error::TryFromIntError>>::from>
 227f1a5:	mov    0x20(%rsp),%r14
 227f1aa:	jmp    227f219 <<ferroscript::tier0::linked::Data>::plan+0x7f9>
 227f1ac:	mov    $0x21,%esi
 227f1b1:	lea    -0x20c56e9(%rip),%rdi        # 1b9acf <anon.b89062b327114c9217e9595637e8874a.733.llvm.2133475339045316601+0x17cc>
 227f1b8:	jmp    227f20f <<ferroscript::tier0::linked::Data>::plan+0x7ef>
 227f1ba:	lea    0x40(%rsp),%rdi
 227f1bf:	call   *0x2088d43(%rip)        # 4307f08 <_DYNAMIC+0x36a0>
 227f1c5:	lea    -0x20cbe06(%rip),%rdi        # 1b33c6 <anon.b89062b327114c9217e9595637e8874a.528.llvm.2133475339045316601+0x7a>
 227f1cc:	lea    0x40(%rsp),%rdx
 227f1d1:	mov    $0x1d,%esi
 227f1d6:	call   207d140 <<anyhow::Error>::construct::<anyhow::wrapper::DisplayError<&str>>>
 227f1db:	mov    0x20(%rsp),%r14
 227f1e0:	jmp    227f219 <<ferroscript::tier0::linked::Data>::plan+0x7f9>
 227f1e2:	lea    -0x20cd7f0(%rip),%rdi        # 1b19f9 <anon.b89062b327114c9217e9595637e8874a.1.llvm.2133475339045316601+0x98>
 227f1e9:	mov    $0x1d,%esi
 227f1ee:	call   207c5c0 <<anyhow::Error>::msg::<&str>>
 227f1f3:	mov    0x20(%rsp),%r14
 227f1f8:	jmp    227f219 <<ferroscript::tier0::linked::Data>::plan+0x7f9>
 227f1fa:	lea    -0x20c5732(%rip),%rdi        # 1b9acf <anon.b89062b327114c9217e9595637e8874a.733.llvm.2133475339045316601+0x17cc>
 227f201:	mov    $0x21,%esi
 227f206:	jmp    227f20f <<ferroscript::tier0::linked::Data>::plan+0x7ef>
 227f208:	lea    -0x20cd816(%rip),%rdi        # 1b19f9 <anon.b89062b327114c9217e9595637e8874a.1.llvm.2133475339045316601+0x98>
 227f20f:	call   207c5c0 <<anyhow::Error>::msg::<&str>>
 227f214:	mov    0x20(%rsp),%r14
 227f219:	mov    %rax,0x8(%r14)
 227f21d:	movq   $0xffffffffffffffff,(%r14)
 227f224:	mov    (%rsp),%rax
 227f228:	test   %rax,%rax
 227f22b:	je     227f242 <<ferroscript::tier0::linked::Data>::plan+0x822>
 227f22d:	mov    0x8(%rsp),%rdi
 227f232:	shl    $0x3,%rax
 227f236:	lea    (%rax,%rax,2),%rsi
 227f23a:	xor    %edx,%edx
 227f23c:	call   *0x20858be(%rip)        # 4304b00 <_DYNAMIC+0x298>
 227f242:	mov    %r14,%rax
 227f245:	add    $0x78,%rsp
 227f249:	pop    %rbx
 227f24a:	pop    %r12
 227f24c:	pop    %r13
 227f24e:	pop    %r14
 227f250:	pop    %r15
 227f252:	pop    %rbp
 227f253:	ret
 227f254:	lea    -0x20cc087(%rip),%rdi        # 1b31d4 <anon.b89062b327114c9217e9595637e8874a.443.llvm.2133475339045316601+0x5c>
 227f25b:	jmp    227f1e9 <<ferroscript::tier0::linked::Data>::plan+0x7c9>
 227f25d:	mov    $0x21,%esi
 227f262:	lea    -0x20c57bb(%rip),%rdi        # 1b9aae <anon.b89062b327114c9217e9595637e8874a.733.llvm.2133475339045316601+0x17ab>
 227f269:	jmp    227f20f <<ferroscript::tier0::linked::Data>::plan+0x7ef>
 227f26b:	jmp    227f277 <<ferroscript::tier0::linked::Data>::plan+0x857>
 227f26d:	jmp    227f277 <<ferroscript::tier0::linked::Data>::plan+0x857>
 227f26f:	jmp    227f277 <<ferroscript::tier0::linked::Data>::plan+0x857>
 227f271:	jmp    227f277 <<ferroscript::tier0::linked::Data>::plan+0x857>
 227f273:	jmp    227f277 <<ferroscript::tier0::linked::Data>::plan+0x857>
 227f275:	jmp    227f277 <<ferroscript::tier0::linked::Data>::plan+0x857>
 227f277:	mov    %rax,%rbx
 227f27a:	mov    (%rsp),%rax
 227f27e:	test   %rax,%rax
 227f281:	je     227f298 <<ferroscript::tier0::linked::Data>::plan+0x878>
 227f283:	mov    0x8(%rsp),%rdi
 227f288:	shl    $0x3,%rax
 227f28c:	lea    (%rax,%rax,2),%rsi
 227f290:	xor    %edx,%edx
 227f292:	call   *0x2085868(%rip)        # 4304b00 <_DYNAMIC+0x298>
 227f298:	mov    %rbx,%rdi
 227f29b:	call   41e8ec0 <_Unwind_Resume@plt>
