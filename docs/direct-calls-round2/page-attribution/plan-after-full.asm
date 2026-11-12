
target/direct-calls-round2/checked/bin/after:     file format elf64-x86-64


Disassembly of section .text:

00000000022690f0 <<ferroscript::tier0::linked::Data>::plan>:
 22690f0:	push   %rbp
 22690f1:	push   %r15
 22690f3:	push   %r14
 22690f5:	push   %r13
 22690f7:	push   %r12
 22690f9:	push   %rbx
 22690fa:	sub    $0x98,%rsp
 2269101:	mov    %r9d,0x44(%rsp)
 2269106:	mov    %r8,0x50(%rsp)
 226910b:	mov    %rdx,%r8
 226910e:	mov    %rdi,0x8(%rsp)
 2269113:	movq   $0x0,0x20(%rsp)
 226911c:	movq   $0x8,0x28(%rsp)
 2269125:	movq   $0x0,0x30(%rsp)
 226912e:	mov    (%rsi),%rax
 2269131:	mov    0x8(%rsi),%rdx
 2269135:	mov    %rdx,%rbx
 2269138:	sub    %rax,%rbx
 226913b:	setb   %dil
 226913f:	not    %dil
 2269142:	cmp    %rcx,%rdx
 2269145:	setbe  %cl
 2269148:	test   %cl,%dil
 226914b:	jne    22691a6 <<ferroscript::tier0::linked::Data>::plan+0xb6>
 226914d:	lea    0x60(%rsp),%rdi
 2269152:	call   *0x209c308(%rip)        # 4305460 <_DYNAMIC+0x3678>
 2269158:	mov    0x8(%rsp),%rbx
 226915d:	lea    -0x220d884(%rip),%rdi        # 5b8e0 <anon.d1692595b20f130bc68ef6a6afe13f8f.716.llvm.1703320578701525680+0xa0>
 2269164:	lea    0x60(%rsp),%rdx
 2269169:	mov    $0x20,%esi
 226916e:	call   228c3b0 <<anyhow::Error>::construct::<anyhow::wrapper::DisplayError<&str>>>
 2269173:	mov    %rax,0x8(%rbx)
 2269177:	movq   $0xffffffffffffffff,(%rbx)
 226917e:	mov    0x20(%rsp),%rax
 2269183:	test   %rax,%rax
 2269186:	je     2269768 <<ferroscript::tier0::linked::Data>::plan+0x678>
 226918c:	mov    0x28(%rsp),%rdi
 2269191:	shl    $0x3,%rax
 2269195:	lea    (%rax,%rax,2),%rsi
 2269199:	xor    %edx,%edx
 226919b:	call   *0x2098edf(%rip)        # 4302080 <_DYNAMIC+0x298>
 22691a1:	jmp    2269768 <<ferroscript::tier0::linked::Data>::plan+0x678>
 22691a6:	test   %rbx,%rbx
 22691a9:	je     2269752 <<ferroscript::tier0::linked::Data>::plan+0x662>
 22691af:	add    %rax,%r8
 22691b2:	movzbl 0x18(%rsi),%eax
 22691b6:	mov    %al,0x17(%rsp)
 22691ba:	mov    $0x1,%cl
 22691bc:	movq   $0x0,0x38(%rsp)
 22691c5:	movq   $0x0,0x48(%rsp)
 22691ce:	xor    %r15d,%r15d
 22691d1:	movl   $0x0,0x1c(%rsp)
 22691d9:	movl   $0x0,0x18(%rsp)
 22691e1:	xor    %eax,%eax
 22691e3:	data16 data16 data16 cs nopw 0x0(%rax,%rax,1)
 22691f0:	cmpb   $0x0,0x17(%rsp)
 22691f5:	je     22692c0 <<ferroscript::tier0::linked::Data>::plan+0x1d0>
 22691fb:	test   $0x1,%cl
 22691fe:	je     2269370 <<ferroscript::tier0::linked::Data>::plan+0x280>
 2269204:	cmp    $0x5,%rbx
 2269208:	jbe    226937a <<ferroscript::tier0::linked::Data>::plan+0x28a>
 226920e:	movzbl (%r8),%ecx
 2269212:	mov    %ecx,%edx
 2269214:	and    $0x7f,%ecx
 2269217:	mov    $0x1,%eax
 226921c:	test   %dl,%dl
 226921e:	jns    2269430 <<ferroscript::tier0::linked::Data>::plan+0x340>
 2269224:	movzbl 0x1(%r8),%eax
 2269229:	mov    %eax,%edx
 226922b:	and    $0x7f,%eax
 226922e:	shl    $0x7,%eax
 2269231:	or     %rax,%rcx
 2269234:	mov    $0x2,%eax
 2269239:	test   %dl,%dl
 226923b:	jns    2269430 <<ferroscript::tier0::linked::Data>::plan+0x340>
 2269241:	movzbl 0x2(%r8),%eax
 2269246:	mov    %eax,%edx
 2269248:	and    $0x7f,%eax
 226924b:	shl    $0xe,%eax
 226924e:	or     %rax,%rcx
 2269251:	mov    $0x3,%eax
 2269256:	test   %dl,%dl
 2269258:	jns    2269430 <<ferroscript::tier0::linked::Data>::plan+0x340>
 226925e:	movzbl 0x3(%r8),%eax
 2269263:	mov    %eax,%edx
 2269265:	and    $0x7f,%eax
 2269268:	shl    $0x15,%eax
 226926b:	or     %rax,%rcx
 226926e:	mov    $0x4,%eax
 2269273:	test   %dl,%dl
 2269275:	jns    2269430 <<ferroscript::tier0::linked::Data>::plan+0x340>
 226927b:	movzbl 0x4(%r8),%eax
 2269280:	mov    %eax,%edx
 2269282:	and    $0x7f,%eax
 2269285:	shl    $0x1c,%rax
 2269289:	or     %rax,%rcx
 226928c:	mov    $0x5,%eax
 2269291:	test   %dl,%dl
 2269293:	jns    2269430 <<ferroscript::tier0::linked::Data>::plan+0x340>
 2269299:	movzbl 0x5(%r8),%eax
 226929e:	test   %al,%al
 22692a0:	js     2269894 <<ferroscript::tier0::linked::Data>::plan+0x7a4>
 22692a6:	and    $0x7f,%eax
 22692a9:	shl    $0x23,%rax
 22692ad:	or     %rax,%rcx
 22692b0:	mov    $0x6,%eax
 22692b5:	jmp    2269430 <<ferroscript::tier0::linked::Data>::plan+0x340>
 22692ba:	nopw   0x0(%rax,%rax,1)
 22692c0:	cmp    $0x7,%rbx
 22692c4:	jbe    2269870 <<ferroscript::tier0::linked::Data>::plan+0x780>
 22692ca:	mov    (%r8),%r14d
 22692cd:	mov    0x4(%r8),%r12d
 22692d1:	add    $0x8,%r8
 22692d5:	add    $0xfffffffffffffff8,%rbx
 22692d9:	xor    %r13d,%r13d
 22692dc:	mov    %r14d,%ecx
 22692df:	test   %eax,%eax
 22692e1:	mov    %r8,0x58(%rsp)
 22692e6:	je     226967c <<ferroscript::tier0::linked::Data>::plan+0x58c>
 22692ec:	mov    %eax,%edx
 22692ee:	imul   %r13,%rdx
 22692f2:	jo     226977d <<ferroscript::tier0::linked::Data>::plan+0x68d>
 22692f8:	add    %rcx,%rdx
 22692fb:	jo     226977d <<ferroscript::tier0::linked::Data>::plan+0x68d>
 2269301:	mov    $0x201,%esi
 2269306:	mov    $0xffffffff,%edi
 226930b:	cmp    %rdi,%rdx
 226930e:	jg     2269330 <<ferroscript::tier0::linked::Data>::plan+0x240>
 2269310:	mov    %rdx,%rsi
 2269313:	shl    $0x20,%rsi
 2269317:	mov    $0x301,%r15d
 226931d:	test   %rdx,%rdx
 2269320:	jns    226933b <<ferroscript::tier0::linked::Data>::plan+0x24b>
 2269322:	test   %r15b,%r15b
 2269325:	je     2269347 <<ferroscript::tier0::linked::Data>::plan+0x257>
 2269327:	jmp    22697a8 <<ferroscript::tier0::linked::Data>::plan+0x6b8>
 226932c:	nopl   0x0(%rax)
 2269330:	mov    $0x301,%r15d
 2269336:	test   %rdx,%rdx
 2269339:	js     2269322 <<ferroscript::tier0::linked::Data>::plan+0x232>
 226933b:	mov    %rsi,%r15
 226933e:	test   %r15b,%r15b
 2269341:	jne    22697a8 <<ferroscript::tier0::linked::Data>::plan+0x6b8>
 2269347:	inc    %eax
 2269349:	shr    $0x20,%r15
 226934d:	movl   $0x0,0x18(%rsp)
 2269355:	mov    %eax,%ebp
 2269357:	mov    $0x1d,%esi
 226935c:	cmp    $0x3,%r12d
 2269360:	jb     226969d <<ferroscript::tier0::linked::Data>::plan+0x5ad>
 2269366:	jmp    2269692 <<ferroscript::tier0::linked::Data>::plan+0x5a2>
 226936b:	nopl   0x0(%rax,%rax,1)
 2269370:	mov    0x48(%rsp),%r13
 2269375:	jmp    2269600 <<ferroscript::tier0::linked::Data>::plan+0x510>
 226937a:	mov    $0x21,%esi
 226937f:	test   %rbx,%rbx
 2269382:	je     2269851 <<ferroscript::tier0::linked::Data>::plan+0x761>
 2269388:	movzbl (%r8),%ecx
 226938c:	mov    %ecx,%edx
 226938e:	and    $0x7f,%ecx
 2269391:	mov    $0x1,%eax
 2269396:	test   %dl,%dl
 2269398:	jns    2269430 <<ferroscript::tier0::linked::Data>::plan+0x340>
 226939e:	cmp    $0x1,%rbx
 22693a2:	je     2269851 <<ferroscript::tier0::linked::Data>::plan+0x761>
 22693a8:	movzbl 0x1(%r8),%eax
 22693ad:	mov    %eax,%edx
 22693af:	and    $0x7f,%eax
 22693b2:	shl    $0x7,%eax
 22693b5:	or     %rax,%rcx
 22693b8:	mov    $0x2,%eax
 22693bd:	test   %dl,%dl
 22693bf:	jns    2269430 <<ferroscript::tier0::linked::Data>::plan+0x340>
 22693c1:	cmp    $0x2,%rbx
 22693c5:	je     2269851 <<ferroscript::tier0::linked::Data>::plan+0x761>
 22693cb:	movzbl 0x2(%r8),%eax
 22693d0:	mov    %eax,%edx
 22693d2:	and    $0x7f,%eax
 22693d5:	shl    $0xe,%eax
 22693d8:	or     %rax,%rcx
 22693db:	mov    $0x3,%eax
 22693e0:	test   %dl,%dl
 22693e2:	jns    2269430 <<ferroscript::tier0::linked::Data>::plan+0x340>
 22693e4:	cmp    $0x3,%rbx
 22693e8:	je     2269851 <<ferroscript::tier0::linked::Data>::plan+0x761>
 22693ee:	movzbl 0x3(%r8),%eax
 22693f3:	mov    %eax,%edx
 22693f5:	and    $0x7f,%eax
 22693f8:	shl    $0x15,%eax
 22693fb:	or     %rax,%rcx
 22693fe:	mov    $0x4,%eax
 2269403:	test   %dl,%dl
 2269405:	jns    2269430 <<ferroscript::tier0::linked::Data>::plan+0x340>
 2269407:	cmp    $0x4,%rbx
 226940b:	je     2269851 <<ferroscript::tier0::linked::Data>::plan+0x761>
 2269411:	movzbl 0x4(%r8),%eax
 2269416:	test   %al,%al
 2269418:	js     2269851 <<ferroscript::tier0::linked::Data>::plan+0x761>
 226941e:	and    $0x7f,%eax
 2269421:	shl    $0x1c,%rax
 2269425:	or     %rax,%rcx
 2269428:	mov    $0x5,%eax
 226942d:	nopl   (%rax)
 2269430:	sub    %rax,%rbx
 2269433:	add    %rax,%r8
 2269436:	mov    %rcx,%rax
 2269439:	shr    $0x4,%rax
 226943d:	mov    %rcx,%r13
 2269440:	shl    $0x3c,%r13
 2269444:	sar    $0x3f,%r13
 2269448:	xor    %rax,%r13
 226944b:	movaps -0x221ae82(%rip),%xmm0        # 4e5d0 <anon.2840fbcff3d118a5932b68ef1bb1a00e.0.llvm.6947190466527267044>
 2269452:	movaps %xmm0,0x60(%rsp)
 2269457:	mov    %ecx,%eax
 2269459:	and    $0x6,%eax
 226945c:	mov    0x60(%rsp,%rax,2),%eax
 2269460:	mov    %eax,0x1c(%rsp)
 2269464:	mov    $0x1,%eax
 2269469:	test   $0x1,%cl
 226946c:	je     2269600 <<ferroscript::tier0::linked::Data>::plan+0x510>
 2269472:	cmp    $0x5,%rbx
 2269476:	jbe    22694e7 <<ferroscript::tier0::linked::Data>::plan+0x3f7>
 2269478:	movzbl (%r8),%eax
 226947c:	mov    %eax,%edx
 226947e:	and    $0x7f,%eax
 2269481:	mov    $0x1,%ecx
 2269486:	test   %dl,%dl
 2269488:	jns    22694d9 <<ferroscript::tier0::linked::Data>::plan+0x3e9>
 226948a:	movzbl 0x1(%r8),%ecx
 226948f:	mov    %ecx,%edx
 2269491:	and    $0x7f,%ecx
 2269494:	shl    $0x7,%ecx
 2269497:	or     %rcx,%rax
 226949a:	mov    $0x2,%ecx
 226949f:	test   %dl,%dl
 22694a1:	jns    22694d9 <<ferroscript::tier0::linked::Data>::plan+0x3e9>
 22694a3:	movzbl 0x2(%r8),%ecx
 22694a8:	mov    %ecx,%edx
 22694aa:	and    $0x7f,%ecx
 22694ad:	shl    $0xe,%ecx
 22694b0:	or     %rcx,%rax
 22694b3:	mov    $0x3,%ecx
 22694b8:	test   %dl,%dl
 22694ba:	jns    22694d9 <<ferroscript::tier0::linked::Data>::plan+0x3e9>
 22694bc:	movzbl 0x3(%r8),%ecx
 22694c1:	mov    %ecx,%edx
 22694c3:	and    $0x7f,%ecx
 22694c6:	shl    $0x15,%ecx
 22694c9:	or     %rcx,%rax
 22694cc:	mov    $0x4,%ecx
 22694d1:	test   %dl,%dl
 22694d3:	js     22695a4 <<ferroscript::tier0::linked::Data>::plan+0x4b4>
 22694d9:	sub    %rcx,%rbx
 22694dc:	add    %rcx,%r8
 22694df:	add    $0x3,%eax
 22694e2:	jmp    2269600 <<ferroscript::tier0::linked::Data>::plan+0x510>
 22694e7:	mov    $0x21,%esi
 22694ec:	test   %rbx,%rbx
 22694ef:	je     2269851 <<ferroscript::tier0::linked::Data>::plan+0x761>
 22694f5:	movzbl (%r8),%ecx
 22694f9:	mov    %ecx,%edx
 22694fb:	and    $0x7f,%ecx
 22694fe:	mov    $0x1,%eax
 2269503:	test   %dl,%dl
 2269505:	jns    22695da <<ferroscript::tier0::linked::Data>::plan+0x4ea>
 226950b:	cmp    $0x1,%rbx
 226950f:	je     2269851 <<ferroscript::tier0::linked::Data>::plan+0x761>
 2269515:	movzbl 0x1(%r8),%eax
 226951a:	mov    %eax,%edx
 226951c:	and    $0x7f,%eax
 226951f:	shl    $0x7,%eax
 2269522:	or     %rax,%rcx
 2269525:	mov    $0x2,%eax
 226952a:	test   %dl,%dl
 226952c:	jns    22695da <<ferroscript::tier0::linked::Data>::plan+0x4ea>
 2269532:	cmp    $0x2,%rbx
 2269536:	je     2269851 <<ferroscript::tier0::linked::Data>::plan+0x761>
 226953c:	movzbl 0x2(%r8),%eax
 2269541:	mov    %eax,%edx
 2269543:	and    $0x7f,%eax
 2269546:	shl    $0xe,%eax
 2269549:	or     %rax,%rcx
 226954c:	mov    $0x3,%eax
 2269551:	test   %dl,%dl
 2269553:	jns    22695da <<ferroscript::tier0::linked::Data>::plan+0x4ea>
 2269559:	cmp    $0x3,%rbx
 226955d:	je     2269851 <<ferroscript::tier0::linked::Data>::plan+0x761>
 2269563:	movzbl 0x3(%r8),%eax
 2269568:	mov    %eax,%edx
 226956a:	and    $0x7f,%eax
 226956d:	shl    $0x15,%eax
 2269570:	or     %rax,%rcx
 2269573:	mov    $0x4,%eax
 2269578:	test   %dl,%dl
 226957a:	jns    22695da <<ferroscript::tier0::linked::Data>::plan+0x4ea>
 226957c:	cmp    $0x4,%rbx
 2269580:	je     2269851 <<ferroscript::tier0::linked::Data>::plan+0x761>
 2269586:	movzbl 0x4(%r8),%eax
 226958b:	test   %al,%al
 226958d:	js     2269851 <<ferroscript::tier0::linked::Data>::plan+0x761>
 2269593:	and    $0x7f,%eax
 2269596:	shl    $0x1c,%rax
 226959a:	or     %rax,%rcx
 226959d:	mov    $0x5,%eax
 22695a2:	jmp    22695da <<ferroscript::tier0::linked::Data>::plan+0x4ea>
 22695a4:	movzbl 0x4(%r8),%ecx
 22695a9:	mov    %ecx,%edx
 22695ab:	and    $0x7f,%ecx
 22695ae:	shl    $0x1c,%rcx
 22695b2:	or     %rax,%rcx
 22695b5:	mov    $0x5,%eax
 22695ba:	test   %dl,%dl
 22695bc:	jns    22695da <<ferroscript::tier0::linked::Data>::plan+0x4ea>
 22695be:	movzbl 0x5(%r8),%eax
 22695c3:	test   %al,%al
 22695c5:	js     2269894 <<ferroscript::tier0::linked::Data>::plan+0x7a4>
 22695cb:	and    $0x7f,%eax
 22695ce:	shl    $0x23,%rax
 22695d2:	or     %rax,%rcx
 22695d5:	mov    $0x6,%eax
 22695da:	mov    %rcx,%rdx
 22695dd:	shr    $0x20,%rdx
 22695e1:	jne    2269812 <<ferroscript::tier0::linked::Data>::plan+0x722>
 22695e7:	mov    $0xfffffffd,%edx
 22695ec:	cmp    %rdx,%rcx
 22695ef:	jae    2269826 <<ferroscript::tier0::linked::Data>::plan+0x736>
 22695f5:	add    %rax,%r8
 22695f8:	sub    %rax,%rbx
 22695fb:	add    $0x3,%ecx
 22695fe:	mov    %ecx,%eax
 2269600:	mov    %r15d,%ecx
 2269603:	add    %r13,%rcx
 2269606:	mov    %rcx,%rdx
 2269609:	shr    $0x20,%rdx
 226960d:	mov    $0x201,%edx
 2269612:	jne    2269640 <<ferroscript::tier0::linked::Data>::plan+0x550>
 2269614:	mov    %rcx,%rdx
 2269617:	shl    $0x20,%rdx
 226961b:	mov    $0x301,%r14d
 2269621:	test   %rcx,%rcx
 2269624:	jns    226964b <<ferroscript::tier0::linked::Data>::plan+0x55b>
 2269626:	cmp    $0x1,%r14b
 226962a:	jne    2269658 <<ferroscript::tier0::linked::Data>::plan+0x568>
 226962c:	jmp    22697b9 <<ferroscript::tier0::linked::Data>::plan+0x6c9>
 2269631:	data16 data16 data16 data16 data16 cs nopw 0x0(%rax,%rax,1)
 2269640:	mov    $0x301,%r14d
 2269646:	test   %rcx,%rcx
 2269649:	js     2269626 <<ferroscript::tier0::linked::Data>::plan+0x536>
 226964b:	mov    %rdx,%r14
 226964e:	cmp    $0x1,%r14b
 2269652:	je     22697b9 <<ferroscript::tier0::linked::Data>::plan+0x6c9>
 2269658:	shr    $0x20,%r14
 226965c:	dec    %eax
 226965e:	mov    %r13,0x48(%rsp)
 2269663:	mov    %eax,0x18(%rsp)
 2269667:	mov    0x1c(%rsp),%r12d
 226966c:	mov    %r14d,%ecx
 226966f:	test   %eax,%eax
 2269671:	mov    %r8,0x58(%rsp)
 2269676:	jne    22692ec <<ferroscript::tier0::linked::Data>::plan+0x1fc>
 226967c:	mov    $0x1,%ebp
 2269681:	mov    %r14d,%r15d
 2269684:	xor    %r13d,%r13d
 2269687:	mov    $0x1d,%esi
 226968c:	cmp    $0x3,%r12d
 2269690:	jb     226969d <<ferroscript::tier0::linked::Data>::plan+0x5ad>
 2269692:	mov    %r12d,%eax
 2269695:	neg    %eax
 2269697:	jno    226988b <<ferroscript::tier0::linked::Data>::plan+0x79b>
 226969d:	mov    %ebp,%eax
 226969f:	sub    $0x1,%eax
 22696a2:	mov    $0x0,%edx
 22696a7:	cmovb  %edx,%eax
 22696aa:	imul   %r13,%rax
 22696ae:	add    %rcx,%rax
 22696b1:	js     226985a <<ferroscript::tier0::linked::Data>::plan+0x76a>
 22696b7:	cmp    %rcx,%rax
 22696ba:	cmova  %rax,%rcx
 22696be:	add    $0x4,%rcx
 22696c2:	cmp    0x50(%rsp),%rcx
 22696c7:	ja     226985a <<ferroscript::tier0::linked::Data>::plan+0x76a>
 22696cd:	xor    %eax,%eax
 22696cf:	cmpb   $0x0,0xd0(%rsp)
 22696d7:	je     22696df <<ferroscript::tier0::linked::Data>::plan+0x5ef>
 22696d9:	cmp    $0x1,%r12d
 22696dd:	je     2269737 <<ferroscript::tier0::linked::Data>::plan+0x647>
 22696df:	test   $0x7fffffff,%r12d
 22696e6:	jne    22696ef <<ferroscript::tier0::linked::Data>::plan+0x5ff>
 22696e8:	cmpb   $0x0,0x44(%rsp)
 22696ed:	jne    2269737 <<ferroscript::tier0::linked::Data>::plan+0x647>
 22696ef:	mov    0x38(%rsp),%rax
 22696f4:	cmp    0x20(%rsp),%rax
 22696f9:	jne    2269706 <<ferroscript::tier0::linked::Data>::plan+0x616>
 22696fb:	lea    0x20(%rsp),%rdi
 2269700:	call   *0x209dd52(%rip)        # 4307458 <_DYNAMIC+0x5670>
 2269706:	mov    0x28(%rsp),%rax
 226970b:	mov    0x38(%rsp),%rdx
 2269710:	lea    (%rdx,%rdx,2),%rcx
 2269714:	mov    %r13,(%rax,%rcx,8)
 2269718:	mov    %r14d,0x8(%rax,%rcx,8)
 226971d:	mov    %r12d,0xc(%rax,%rcx,8)
 2269722:	mov    %ebp,0x10(%rax,%rcx,8)
 2269726:	inc    %rdx
 2269729:	mov    %rdx,0x38(%rsp)
 226972e:	mov    %rdx,0x30(%rsp)
 2269733:	mov    0x18(%rsp),%eax
 2269737:	test   %eax,%eax
 2269739:	sete   %cl
 226973c:	test   %rbx,%rbx
 226973f:	mov    0x58(%rsp),%r8
 2269744:	jne    22691f0 <<ferroscript::tier0::linked::Data>::plan+0x100>
 226974a:	test   %eax,%eax
 226974c:	jne    22691f0 <<ferroscript::tier0::linked::Data>::plan+0x100>
 2269752:	mov    0x30(%rsp),%rax
 2269757:	mov    0x8(%rsp),%rbx
 226975c:	mov    %rax,0x10(%rbx)
 2269760:	movups 0x20(%rsp),%xmm0
 2269765:	movups %xmm0,(%rbx)
 2269768:	mov    %rbx,%rax
 226976b:	add    $0x98,%rsp
 2269772:	pop    %rbx
 2269773:	pop    %r12
 2269775:	pop    %r13
 2269777:	pop    %r14
 2269779:	pop    %r15
 226977b:	pop    %rbp
 226977c:	ret
 226977d:	lea    0x60(%rsp),%rdi
 2269782:	call   *0x209bcd8(%rip)        # 4305460 <_DYNAMIC+0x3678>
 2269788:	mov    0x8(%rsp),%rbx
 226978d:	lea    -0x20d5d42(%rip),%rdi        # 193a52 <anon.cf46133fff7ec489d54e7813f1acf772.517.llvm.14648980926343837852+0x97>
 2269794:	lea    0x60(%rsp),%rdx
 2269799:	mov    $0x21,%esi
 226979e:	call   228c3b0 <<anyhow::Error>::construct::<anyhow::wrapper::DisplayError<&str>>>
 22697a3:	jmp    2269173 <<ferroscript::tier0::linked::Data>::plan+0x83>
 22697a8:	mov    $0x21,%edx
 22697ad:	mov    %r15,%r14
 22697b0:	lea    -0x20d5d65(%rip),%rsi        # 193a52 <anon.cf46133fff7ec489d54e7813f1acf772.517.llvm.14648980926343837852+0x97>
 22697b7:	jmp    22697fc <<ferroscript::tier0::linked::Data>::plan+0x70c>
 22697b9:	movabs $0xffffffff00000000,%rax
 22697c3:	add    %rax,%r13
 22697c6:	movabs $0xfffffffe00000000,%rax
 22697d0:	xor    %ecx,%ecx
 22697d2:	cmp    %rax,%r13
 22697d5:	seta   %cl
 22697d8:	movabs $0xfffffffe00000001,%rax
 22697e2:	cmp    %rax,%r13
 22697e5:	lea    0x1f(%rcx,%rcx,1),%rdx
 22697ea:	lea    -0x20ce741(%rip),%rax        # 19b0b0 <anon.ff98ec8450e73d9ed9f5914333a735b6.310.llvm.15799534148406796439>
 22697f1:	lea    -0x20ce769(%rip),%rsi        # 19b08f <anon.ff98ec8450e73d9ed9f5914333a735b6.309.llvm.15799534148406796439>
 22697f8:	cmovb  %rax,%rsi
 22697fc:	shr    $0x8,%r14
 2269800:	mov    %r14d,%edi
 2269803:	call   23f0170 <<core::num::error::TryFromIntError as anyhow::context::ext::StdError>::ext_context::<&str>>
 2269808:	mov    0x8(%rsp),%rbx
 226980d:	jmp    2269173 <<ferroscript::tier0::linked::Data>::plan+0x83>
 2269812:	mov    $0x2,%edi
 2269817:	call   22f76f0 <<anyhow::Error as core::convert::From<core::num::error::TryFromIntError>>::from>
 226981c:	mov    0x8(%rsp),%rbx
 2269821:	jmp    2269173 <<ferroscript::tier0::linked::Data>::plan+0x83>
 2269826:	lea    0x60(%rsp),%rdi
 226982b:	call   *0x209bc2f(%rip)        # 4305460 <_DYNAMIC+0x3678>
 2269831:	mov    0x8(%rsp),%rbx
 2269836:	lea    -0x20d5e08(%rip),%rdi        # 193a35 <anon.cf46133fff7ec489d54e7813f1acf772.517.llvm.14648980926343837852+0x7a>
 226983d:	lea    0x60(%rsp),%rdx
 2269842:	mov    $0x1d,%esi
 2269847:	call   228c3b0 <<anyhow::Error>::construct::<anyhow::wrapper::DisplayError<&str>>>
 226984c:	jmp    2269173 <<ferroscript::tier0::linked::Data>::plan+0x83>
 2269851:	lea    -0x20cf681(%rip),%rdi        # 19a1d7 <anon.cf46133fff7ec489d54e7813f1acf772.724.llvm.14648980926343837852+0x1864>
 2269858:	jmp    2269861 <<ferroscript::tier0::linked::Data>::plan+0x771>
 226985a:	lea    -0x20d7819(%rip),%rdi        # 192048 <anon.cf46133fff7ec489d54e7813f1acf772.1.llvm.14648980926343837852+0x47>
 2269861:	mov    0x8(%rsp),%rbx
 2269866:	call   228b830 <<anyhow::Error>::msg::<&str>>
 226986b:	jmp    2269173 <<ferroscript::tier0::linked::Data>::plan+0x83>
 2269870:	lea    -0x20d5f64(%rip),%rdi        # 193913 <anon.cf46133fff7ec489d54e7813f1acf772.433.llvm.14648980926343837852+0x10b>
 2269877:	lea    0x1fb1042(%rip),%rdx        # 421a8c0 <anon.cf46133fff7ec489d54e7813f1acf772.507.llvm.14648980926343837852+0x80>
 226987e:	mov    $0x13,%esi
 2269883:	call   *0x20988ff(%rip)        # 4302188 <_DYNAMIC+0x3a0>
 2269889:	ud2
 226988b:	lea    -0x20d6033(%rip),%rdi        # 19385f <anon.cf46133fff7ec489d54e7813f1acf772.433.llvm.14648980926343837852+0x57>
 2269892:	jmp    2269861 <<ferroscript::tier0::linked::Data>::plan+0x771>
 2269894:	mov    $0x21,%esi
 2269899:	mov    0x8(%rsp),%rbx
 226989e:	lea    -0x20cf6ef(%rip),%rdi        # 19a1b6 <anon.cf46133fff7ec489d54e7813f1acf772.724.llvm.14648980926343837852+0x1843>
 22698a5:	jmp    2269866 <<ferroscript::tier0::linked::Data>::plan+0x776>
 22698a7:	jmp    22698ab <<ferroscript::tier0::linked::Data>::plan+0x7bb>
 22698a9:	jmp    22698ab <<ferroscript::tier0::linked::Data>::plan+0x7bb>
 22698ab:	mov    %rax,%rbx
 22698ae:	mov    0x20(%rsp),%rax
 22698b3:	test   %rax,%rax
 22698b6:	je     22698cd <<ferroscript::tier0::linked::Data>::plan+0x7dd>
 22698b8:	mov    0x28(%rsp),%rdi
 22698bd:	shl    $0x3,%rax
 22698c1:	lea    (%rax,%rax,2),%rsi
 22698c5:	xor    %edx,%edx
 22698c7:	call   *0x20987b3(%rip)        # 4302080 <_DYNAMIC+0x298>
 22698cd:	mov    %rbx,%rdi
 22698d0:	call   41e6d40 <_Unwind_Resume@plt>
